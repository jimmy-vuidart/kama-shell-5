//! The font of the whole shell, chosen in the settings: Adwaita or the one of
//! Windows.

/// The family the shell writes its texts in (`font = "…"` in `config.toml`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum UiFont {
    /// Adwaita Sans, the font of GNOME.
    #[default]
    Adwaita,
    /// Segoe UI, the font of Windows (needs the font installed).
    Windows,
}

impl UiFont {
    pub const ALL: [Self; 2] = [Self::Adwaita, Self::Windows];

    /// The name written in `config.toml`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Adwaita => "adwaita",
            Self::Windows => "windows",
        }
    }

    /// The font a name of `config.toml` stands for.
    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|font| font.as_str() == name)
    }

    /// The family name of the font, as installed.
    pub const fn family(self) -> &'static str {
        match self {
            Self::Adwaita => "Adwaita Sans",
            Self::Windows => "Segoe UI",
        }
    }

    /// The name shown in the settings.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Adwaita => "Adwaita",
            Self::Windows => "Windows (Segoe UI)",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_font_reads_back_its_name() {
        for font in UiFont::ALL {
            assert_eq!(UiFont::named(font.as_str()), Some(font));
        }
        assert_eq!(UiFont::named("figtree"), None);
    }
}
