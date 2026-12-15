//! The outputs a sound card could play on but does not: the other HDMI and
//! DisplayPort outputs of a graphics card. PipeWire makes a sink only for
//! the profile in use, so a screen with speakers on another port shows no
//! sink at all. The dock and the settings screen list them beside the
//! sinks, under the name the sink will have; choosing one switches the
//! profile of its card first (`pactl set-card-profile`).

use serde_json::Value;

/// An output reachable by switching the profile of its card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdleOutput {
    /// The name the sink takes once the profile is in use, as in
    /// `pactl list sinks`: what nicknames and visibility are kept under.
    pub sink: String,
    pub card: String,
    pub profile: String,
    /// « AD103 High Definition Audio Controller — Digital Stereo (HDMI 2) ».
    pub description: String,
}

/// The stereo HDMI or DisplayPort profiles of `pactl -f json list cards`
/// that a screen answers on (`available`), other than the one in use.
pub fn idle_outputs(cards_json: &str) -> Vec<IdleOutput> {
    let cards: Vec<Value> = serde_json::from_str(cards_json).unwrap_or_default();
    let mut outputs = Vec::new();
    for card in &cards {
        let Some(name) = card["name"].as_str() else {
            continue;
        };
        let Some(suffix) = name.strip_prefix("alsa_card.") else {
            continue;
        };
        let active = card["active_profile"].as_str().unwrap_or_default();
        let card_description = card["properties"]["device.description"]
            .as_str()
            .unwrap_or(name);
        let Some(profiles) = card["profiles"].as_object() else {
            continue;
        };
        for (profile, details) in profiles {
            let Some(port) = profile.strip_prefix("output:") else {
                continue;
            };
            let stereo_hdmi = port.starts_with("hdmi-stereo") && !port.contains('+');
            let available = details["available"].as_bool().unwrap_or(false);
            if !stereo_hdmi || !available || profile == active {
                continue;
            }
            let described = details["description"].as_str().unwrap_or(port);
            let described = described.strip_prefix("Sortie ").unwrap_or(described);
            outputs.push(IdleOutput {
                sink: format!("alsa_output.{suffix}.{port}"),
                card: name.to_owned(),
                profile: profile.clone(),
                description: format!("{card_description} — {described}"),
            });
        }
    }
    outputs.sort_by(|a, b| a.sink.cmp(&b.sink));
    outputs
}

#[cfg(test)]
mod tests {
    use super::*;

    const CARDS: &str = r#"[
      {"name":"alsa_card.pci-0000_01_00.1","active_profile":"output:hdmi-stereo-extra2",
       "properties":{"device.description":"AD103 High Definition Audio Controller"},
       "profiles":{
         "off":{"description":"Éteint","available":true},
         "output:hdmi-stereo":{"description":"Sortie Stéréo numérique (HDMI)","available":true},
         "output:hdmi-stereo-extra1":{"description":"Sortie Digital Stereo (HDMI 2)","available":true},
         "output:hdmi-stereo-extra2":{"description":"Sortie Digital Stereo (HDMI 3)","available":true},
         "output:hdmi-stereo-extra3":{"description":"Sortie Digital Stereo (HDMI 4)","available":false},
         "output:hdmi-surround-extra1":{"description":"Surround","available":true}}},
      {"name":"alsa_card.usb-Razer","active_profile":"output:analog-stereo+input:analog-stereo",
       "properties":{"device.description":"Razer"},
       "profiles":{"output:analog-stereo":{"description":"Sortie","available":true}}}
    ]"#;

    #[test]
    fn the_other_hdmi_outputs_a_screen_answers_on_are_offered() {
        let outputs = idle_outputs(CARDS);
        let sinks: Vec<_> = outputs.iter().map(|o| o.sink.as_str()).collect();
        assert_eq!(
            sinks,
            [
                "alsa_output.pci-0000_01_00.1.hdmi-stereo",
                "alsa_output.pci-0000_01_00.1.hdmi-stereo-extra1",
            ]
        );
        assert_eq!(outputs[1].profile, "output:hdmi-stereo-extra1");
        assert_eq!(outputs[1].card, "alsa_card.pci-0000_01_00.1");
        assert_eq!(
            outputs[1].description,
            "AD103 High Definition Audio Controller — Digital Stereo (HDMI 2)"
        );
    }

    #[test]
    fn broken_answers_give_nothing() {
        assert!(idle_outputs("").is_empty());
        assert!(idle_outputs("[{}]").is_empty());
    }
}
