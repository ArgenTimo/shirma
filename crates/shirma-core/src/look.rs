//! Small pictures for the window: pages read from a scan and pictures inside a Word document.

use crate::docx::Package;
use crate::ocr::Picture;
use crate::xml::{self, Scanner};
use image::{DynamicImage, ImageReader, Limits, RgbImage};
use std::io::Cursor;

/// The longest side of a scanned page, in pixels: small print is still readable.
const PAGE: u32 = 1600;
/// The longest side of a picture inside the text.
const INSIDE: u32 = 640;

/// A page as a small JPEG.
pub fn page(picture: &Picture) -> Option<Vec<u8>> {
    let size = |n: usize| u32::try_from(n).ok();
    // PDFium gives blue first.
    let data = picture.data.as_chunks::<3>().0.iter().flat_map(|p| [p[2], p[1], p[0]]).collect();
    let image = DynamicImage::from(RgbImage::from_raw(size(picture.width)?, size(picture.height)?, data)?);
    let mut out = Vec::new();
    let small = if image.width().max(image.height()) > PAGE { image.thumbnail(PAGE, PAGE) } else { image };
    small.write_with_encoder(image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 60)).ok()?;
    Some(out)
}

/// A picture of the document made small enough for the window. `None`: the format is not a picture we can draw.
pub fn inside(data: &[u8]) -> Option<Vec<u8>> {
    let mut reader = ImageReader::new(Cursor::new(data)).with_guessed_format().ok()?;
    let mut limits = Limits::default();
    // A small file may unpack into an enormous picture.
    limits.max_alloc = Some(256 << 20);
    reader.limits(limits);
    let image = reader.decode().ok()?;
    let small = if image.width().max(image.height()) > INSIDE { image.thumbnail(INSIDE, INSIDE) } else { image };
    let mut out = Cursor::new(Vec::new());
    small.to_rgba8().write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some(out.into_inner())
}

/// The bytes of a picture by its relationship id in a part of the document.
pub fn find<'a>(package: &'a Package, part: &str, id: &str) -> Option<&'a [u8]> {
    let (folder, name) = part.rsplit_once('/')?;
    let rels = package.part_str(&format!("{folder}/_rels/{name}.rels")).ok()?;
    let target = Scanner::new(rels).flatten().find_map(|t| {
        let all = xml::attributes(rels, t.range);
        let value = |k: &str| all.iter().find(|(name, _)| *name == k).map(|(_, r)| xml::unescape(&rels[r.clone()]));
        (value("Id")? == id).then(|| value("Target")).flatten()
    })?;
    let mut path: Vec<&str> = if target.starts_with('/') { vec![] } else { folder.split('/').collect() };
    for step in target.split('/').filter(|s| !s.is_empty() && *s != ".") {
        if step == ".." {
            path.pop();
        } else {
            path.push(step);
        }
    }
    package.get(&path.join("/"))
}

/// For the window: a page may show a picture only from its own address, or from one that holds the picture itself.
pub fn address(data: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let kind = if data.starts_with(&[0xFF, 0xD8]) { "jpeg" } else { "png" };
    let mut out = format!("data:image/{kind};base64,");
    for three in data.chunks(3) {
        let n = three.iter().fold(0u32, |n, b| n << 8 | u32::from(*b)) << (8 * (3 - three.len()));
        for i in 0..4 {
            let letter = LETTERS[(n >> (18 - 6 * i) & 63) as usize];
            out.push(if i > three.len() { '=' } else { char::from(letter) });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::docx::Entry;

    #[test]
    fn addresses_are_base64() {
        for (data, end) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foob", "Zm9vYg==")] {
            assert_eq!(address(data.as_bytes()), format!("data:image/png;base64,{end}"));
        }
    }

    #[test]
    fn pages_and_pictures_become_small() {
        // One red pixel row over white, blue first as PDFium gives it.
        let (width, height) = (2000, 3000);
        let mut data = vec![255u8; width * height * 3];
        data[..width * 3 * 600].as_chunks_mut::<3>().0.iter_mut().for_each(|p| *p = [0, 0, 255]);
        let small = page(&Picture { width, height, data }).unwrap();
        let image = image::load_from_memory(&small).unwrap().to_rgb8();
        assert_eq!(image.dimensions(), (1067, 1600));
        let p = image.get_pixel(500, 100).0;
        assert!(p[0] > 200 && p[2] < 60, "{p:?}");
        let inner = image::load_from_memory(&inside(&small).unwrap()).unwrap();
        assert_eq!(inner.height(), 640);
        assert!(inside(b"\x01\x00\x00\x00 a metafile").is_none() && inside(b"").is_none());
    }

    #[test]
    fn a_picture_is_found_by_its_relationship() {
        let mut package = Package::plain(&["x"]);
        let rels = r#"<Relationships><Relationship Id="rId5" Target="media/a.png"/><Relationship Id="rId6" Target="/word/media/a.png"/><Relationship Id="rId7" Target="../word/media/a.png"/><Relationship Id="rId8" TargetMode="External" Target="http://example.org/a.png"/></Relationships>"#;
        package.entries.push(Entry { name: "word/_rels/document.xml.rels".into(), data: rels.into() });
        package.entries.push(Entry { name: "word/media/a.png".into(), data: b"picture".into() });
        for id in ["rId5", "rId6", "rId7"] {
            assert_eq!(find(&package, "word/document.xml", id), Some(&b"picture"[..]), "{id}");
        }
        assert!(find(&package, "word/document.xml", "rId8").is_none() && find(&package, "x", "rId5").is_none());
    }
}
