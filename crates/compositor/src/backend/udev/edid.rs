//! Pure-Rust EDID base-block parser for monitor identification.
//!
//! Extracts the manufacturer PNP ID, product name and serial number from a
//! DRM connector's `EDID` blob without linking the C `libdisplay-info`
//! library.

use smithay::reexports::drm::control::{Device as ControlDevice, connector};

const EDID_HEADER: [u8; 8] = [0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00];
const BASE_BLOCK_LEN: usize = 128;
const DESCRIPTORS_OFFSET: usize = 54;
const DESCRIPTOR_LEN: usize = 18;
const DESCRIPTOR_COUNT: usize = 4;
const TAG_PRODUCT_NAME: u8 = 0xFC;
const TAG_SERIAL_NUMBER: u8 = 0xFF;

/// Monitor identification strings read from an EDID base block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct EdidInfo {
    pub make: Option<String>,
    pub model: Option<String>,
    pub serial: Option<String>,
}

/// Reads and parses the `EDID` property blob attached to a DRM connector.
pub(super) fn for_connector(
    device: &impl ControlDevice,
    connector: connector::Handle,
) -> Option<EdidInfo> {
    let props = device.get_properties(connector).ok()?;
    let (info, value) = props
        .into_iter()
        .filter_map(|(handle, value)| Some((device.get_property(handle).ok()?, value)))
        .find(|(info, _)| info.name().to_str() == Ok("EDID"))?;

    let blob = info.value_type().convert_value(value).as_blob()?;
    let data = device.get_property_blob(blob).ok()?;
    parse(&data)
}

/// Parses manufacturer, model and serial fields from raw EDID bytes.
pub(super) fn parse(data: &[u8]) -> Option<EdidInfo> {
    if data.len() < BASE_BLOCK_LEN || data[..8] != EDID_HEADER {
        return None;
    }

    let make = parse_pnp_id(u16::from_be_bytes([data[8], data[9]]));
    let product_code = u16::from_le_bytes([data[10], data[11]]);
    let numeric_serial = u32::from_le_bytes([data[12], data[13], data[14], data[15]]);

    let mut model = None;
    let mut serial = None;

    let descriptors_end = DESCRIPTORS_OFFSET + DESCRIPTOR_COUNT * DESCRIPTOR_LEN;
    for desc in data[DESCRIPTORS_OFFSET..descriptors_end]
        .as_chunks::<DESCRIPTOR_LEN>()
        .0
    {
        if desc[0] != 0 || desc[1] != 0 || desc[2] != 0 || desc[4] != 0 {
            continue;
        }
        match desc[3] {
            TAG_PRODUCT_NAME if model.is_none() => {
                model = parse_descriptor_string(&desc[5..DESCRIPTOR_LEN]);
            }
            TAG_SERIAL_NUMBER if serial.is_none() => {
                serial = parse_descriptor_string(&desc[5..DESCRIPTOR_LEN]);
            }
            _ => {}
        }
    }

    let model = model.or_else(|| (product_code != 0).then(|| format!("0x{product_code:04X}")));
    let serial = serial.or_else(|| (numeric_serial != 0).then(|| numeric_serial.to_string()));

    Some(EdidInfo {
        make,
        model,
        serial,
    })
}

fn parse_pnp_id(raw: u16) -> Option<String> {
    let letters = [(raw >> 10) & 0x1F, (raw >> 5) & 0x1F, raw & 0x1F];
    let mut id = String::with_capacity(3);
    for code in letters {
        if !(1..=26).contains(&code) {
            return None;
        }
        id.push((b'A' + (code as u8 - 1)) as char);
    }
    Some(id)
}

fn parse_descriptor_string(bytes: &[u8]) -> Option<String> {
    let end = bytes
        .iter()
        .position(|&b| b == b'\n' || b == 0)
        .unwrap_or(bytes.len());
    let text: String = bytes[..end]
        .iter()
        .filter(|&&b| (0x20..=0x7E).contains(&b))
        .map(|&b| b as char)
        .collect();
    let trimmed = text.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pnp_bytes(a: u8, b: u8, c: u8) -> [u8; 2] {
        let code = ((u16::from(a - b'A' + 1)) << 10)
            | ((u16::from(b - b'A' + 1)) << 5)
            | u16::from(c - b'A' + 1);
        code.to_be_bytes()
    }

    fn base_edid(pnp: [u8; 2], product: u16, serial: u32) -> [u8; BASE_BLOCK_LEN] {
        let mut block = [0u8; BASE_BLOCK_LEN];
        block[..8].copy_from_slice(&EDID_HEADER);
        block[8..10].copy_from_slice(&pnp);
        block[10..12].copy_from_slice(&product.to_le_bytes());
        block[12..16].copy_from_slice(&serial.to_le_bytes());
        block
    }

    fn write_descriptor(block: &mut [u8; BASE_BLOCK_LEN], slot: usize, tag: u8, text: &[u8]) {
        let offset = DESCRIPTORS_OFFSET + slot * DESCRIPTOR_LEN;
        block[offset..offset + 5].copy_from_slice(&[0, 0, 0, tag, 0]);
        let payload = &mut block[offset + 5..offset + DESCRIPTOR_LEN];
        payload.fill(b' ');
        let len = text.len().min(payload.len());
        payload[..len].copy_from_slice(&text[..len]);
        if len < payload.len() {
            payload[len] = b'\n';
        }
    }

    #[test]
    fn parses_pnp_and_text_descriptors() {
        let mut block = base_edid(pnp_bytes(b'D', b'E', b'L'), 0xA0FA, 0x3044544C);
        write_descriptor(&mut block, 1, TAG_SERIAL_NUMBER, b"#ASP0yTzVEQLd");
        write_descriptor(&mut block, 2, TAG_PRODUCT_NAME, b"Dell AW3418DW");

        let info = parse(&block).expect("valid EDID");
        assert_eq!(info.make.as_deref(), Some("DEL"));
        assert_eq!(info.model.as_deref(), Some("Dell AW3418DW"));
        assert_eq!(info.serial.as_deref(), Some("#ASP0yTzVEQLd"));
    }

    #[test]
    fn falls_back_to_numeric_product_and_serial() {
        let mut block = base_edid(pnp_bytes(b'A', b'O', b'C'), 0x2476, 342);
        // Non-zero pixel clock marks a detailed timing block, not a display descriptor.
        block[DESCRIPTORS_OFFSET] = 0x02;
        block[DESCRIPTORS_OFFSET + 1] = 0x3A;

        let info = parse(&block).expect("valid EDID");
        assert_eq!(info.make.as_deref(), Some("AOC"));
        assert_eq!(info.model.as_deref(), Some("0x2476"));
        assert_eq!(info.serial.as_deref(), Some("342"));
    }

    #[test]
    fn omits_zero_fallbacks_and_invalid_pnp() {
        let mut block = base_edid([0, 0], 0, 0);
        write_descriptor(&mut block, 0, TAG_PRODUCT_NAME, b"   ");
        write_descriptor(&mut block, 1, TAG_SERIAL_NUMBER, b"\x01\x02");

        let info = parse(&block).expect("valid header");
        assert_eq!(info.make, None);
        assert_eq!(info.model, None);
        assert_eq!(info.serial, None);
    }

    #[test]
    fn rejects_short_or_malformed_header() {
        assert_eq!(parse(&[]), None);
        assert_eq!(parse(&[0u8; 64]), None);
        assert_eq!(parse(&[0u8; BASE_BLOCK_LEN]), None);
    }
}
