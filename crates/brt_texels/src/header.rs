//! An image's size from the first bytes of its file, without decoding it:
//! PNG, JPEG, Basis Universal and KTX2. What a scene's textures will take is
//! worked out from these before they load ([`crate::fit`]).

/// What [`image_size`] reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImageSize {
    pub width: u32,
    pub height: u32,
    /// A GPU-compressed file (Basis Universal, KTX2): the GPU holds it in
    /// blocks, not in 8-bit channels.
    pub compressed: bool,
}

/// The bytes [`image_size`] needs at most: a JPEG with a large thumbnail or
/// colour profile before its frame header may need more, and then its size is
/// not found in them.
pub const HEAD: usize = 64 * 1024;

/// The size of the image whose file starts with `head`, if it is a PNG,
/// JPEG, Basis Universal or KTX2 file and `head` holds its header.
pub fn image_size(head: &[u8]) -> Option<ImageSize> {
    png(head)
        .or_else(|| jpeg(head))
        .or_else(|| basis(head))
        .or_else(|| ktx2(head))
}

fn be16(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u16::from_be_bytes(bytes.get(at..at + 2)?.try_into().ok()?) as u32)
}

fn be32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn le16(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?) as u32)
}

fn le32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn found(width: u32, height: u32, compressed: bool) -> Option<ImageSize> {
    (width > 0 && height > 0).then_some(ImageSize {
        width,
        height,
        compressed,
    })
}

/// The signature, then the IHDR chunk: width and height at 16 and 20.
fn png(head: &[u8]) -> Option<ImageSize> {
    if head.get(..8)? != b"\x89PNG\r\n\x1a\n" || head.get(12..16)? != b"IHDR" {
        return None;
    }
    found(be32(head, 16)?, be32(head, 20)?, false)
}

/// The segments up to a start-of-frame marker (SOF0 to SOF15, without DHT,
/// JPG and DAC): its height at 5 and width at 7.
fn jpeg(head: &[u8]) -> Option<ImageSize> {
    if head.get(..2)? != [0xff, 0xd8] {
        return None;
    }
    let mut at = 2;
    loop {
        // Fill bytes before a marker.
        while *head.get(at)? == 0xff && *head.get(at + 1)? == 0xff {
            at += 1;
        }
        if *head.get(at)? != 0xff {
            return None;
        }
        let marker = *head.get(at + 1)?;
        // Markers without a length.
        if marker == 0x01 || (0xd0..=0xd9).contains(&marker) {
            at += 2;
            continue;
        }
        let length = be16(head, at + 2)? as usize;
        if (0xc0..=0xcf).contains(&marker) && ![0xc4, 0xc8, 0xcc].contains(&marker) {
            return found(be16(head, at + 7)?, be16(head, at + 5)?, false);
        }
        at += 2 + length;
    }
}

/// The 77-byte header (`basisu_file_headers.h`, every field packed,
/// little-endian): "sB", then at 65 the offset of the slice descriptors,
/// each of which has its level at 3 and its original width and height at 5
/// and 7. The image's size is its first slice of level 0.
fn basis(head: &[u8]) -> Option<ImageSize> {
    if head.get(..2)? != b"sB" || le16(head, 4)? != 77 {
        return None;
    }
    let slices = le32(head, 14)? & 0x00ff_ffff;
    let first = le32(head, 65)? as usize;
    const SLICE: usize = 23;
    for index in 0..slices as usize {
        let at = first + index * SLICE;
        if *head.get(at + 3)? == 0 {
            return found(le16(head, at + 5)?, le16(head, at + 7)?, true);
        }
    }
    None
}

/// The identifier, then (little-endian) the format at 12, the type size at
/// 16, and the width and height at 20 and 24.
fn ktx2(head: &[u8]) -> Option<ImageSize> {
    if head.get(..12)? != b"\xabKTX 20\xbb\r\n\x1a\n" {
        return None;
    }
    // A format of 0 is Basis-supercompressed: compressed on the GPU too.
    let format = le32(head, 12)?;
    let compressed = format == 0 || (131..=184).contains(&format) || (1000054000..1000066013).contains(&format);
    found(le32(head, 20)?, le32(head, 24)?.max(1), compressed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_png_says_its_size_in_its_first_chunk() {
        let mut head = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        head.extend(4096u32.to_be_bytes());
        head.extend(2048u32.to_be_bytes());
        assert_eq!(
            image_size(&head),
            Some(ImageSize {
                width: 4096,
                height: 2048,
                compressed: false
            })
        );
        // Cut short: not found.
        assert_eq!(image_size(&head[..20]), None);
    }

    #[test]
    fn a_jpeg_says_its_size_in_its_frame_header_after_other_segments() {
        let mut head = vec![0xff, 0xd8];
        // An APP0 segment of 16 bytes, then SOF2 (progressive).
        head.extend([0xff, 0xe0, 0x00, 0x10]);
        head.extend([0u8; 14]);
        head.extend([0xff, 0xc2, 0x00, 0x11, 0x08]);
        head.extend(768u16.to_be_bytes());
        head.extend(1024u16.to_be_bytes());
        head.extend([0u8; 10]);
        assert_eq!(
            image_size(&head),
            Some(ImageSize {
                width: 1024,
                height: 768,
                compressed: false
            })
        );
    }

    #[test]
    fn a_ktx2_file_says_its_size_after_its_identifier() {
        let mut head = b"\xabKTX 20\xbb\r\n\x1a\n".to_vec();
        head.extend(0u32.to_le_bytes()); // Basis-supercompressed
        head.extend(1u32.to_le_bytes());
        head.extend(2048u32.to_le_bytes());
        head.extend(2048u32.to_le_bytes());
        assert_eq!(
            image_size(&head),
            Some(ImageSize {
                width: 2048,
                height: 2048,
                compressed: true
            })
        );
    }

    #[test]
    fn something_else_is_not_an_image() {
        assert_eq!(image_size(b"glTF and then some"), None);
        assert_eq!(image_size(&[]), None);
    }
}
