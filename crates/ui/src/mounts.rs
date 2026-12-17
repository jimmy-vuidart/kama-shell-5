//! Decoding of the fields of `/etc/fstab`, `/proc/self/mountinfo` and
//! `/proc/mounts`, shared by the dock (Google Drive) and the file manager.

/// Decodes the octal escapes of mount tables (`\040` for a space): a
/// backslash followed by three octal digits, the first one `0` to `3` so the
/// byte never overflows (`\400` is left as is). Invalid UTF-8 is replaced.
pub fn unescape_octal(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\'
            && let [d0 @ b'0'..=b'3', d1 @ b'0'..=b'7', d2 @ b'0'..=b'7', ..] = bytes[i + 1..]
        {
            out.push(((d0 - b'0') << 6) | ((d1 - b'0') << 3) | (d2 - b'0'));
            i += 4;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_mount_table_escapes() {
        assert_eq!(unescape_octal(r"/mnt/My\040Drive"), "/mnt/My Drive");
        assert_eq!(unescape_octal(r"tab\011and\134back"), "tab\tand\\back");
        assert_eq!(unescape_octal(r"a\040b\400c"), r"a b\400c");
    }

    #[test]
    fn leaves_short_or_invalid_escapes_alone() {
        assert_eq!(unescape_octal(r"end\04"), r"end\04");
        assert_eq!(unescape_octal(r"x\089"), r"x\089");
        assert_eq!(unescape_octal("\\"), "\\");
        assert_eq!(unescape_octal(r"trailing\040"), "trailing ");
        assert_eq!(unescape_octal(""), "");
    }
}
