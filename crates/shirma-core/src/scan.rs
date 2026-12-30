//! Pictures of paper: files from a phone or a scanner, and the sheet inside a photo.

use crate::ocr::{Eyes, Picture, SCALE};
use crate::pdf::Page;
use crate::scan_ink::Paint;
use image::metadata::Orientation;
use image::{ColorType, DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits};
use std::collections::HashSet;
use std::io::Cursor;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageError {
    /// Not a picture, or of a kind the program does not know.
    NotImage,
    TooLarge,
    /// Recognition did not start.
    NotRead,
    Stopped,
}

/// The sides of A4 in points: how large a photographed sheet is nobody knows.
const SHEET: (f32, f32) = (595.0, 842.0);
/// A picture larger than this does not come from a document.
const MAX_SIDE: u32 = 20_000;
const MAX_BYTES: u64 = 600 << 20;

/// More pages than in a PDF the program accepts.
const MAX_PAGES: usize = 2000;

/// The pictures of a file, each as it is meant to be looked at, about 200 dots per inch of an A4 sheet. They are
/// decoded one at a time: a long file of scans does not fit into memory.
pub struct Pictures<'a> {
    data: &'a [u8],
    format: ImageFormat,
    /// Where the pages of a TIFF are described; one zero for the other formats.
    places: std::vec::IntoIter<u32>,
}

impl Iterator for Pictures<'_> {
    type Item = Result<Picture, ImageError>;

    fn next(&mut self) -> Option<Self::Item> {
        let place = self.places.next()?;
        let picture = if self.format == ImageFormat::Tiff {
            // The decoder opens only the first page, so the header is pointed at the page that is wanted.
            let mut own = self.data.to_vec();
            let at = if own.starts_with(b"II") { place.to_le_bytes() } else { place.to_be_bytes() };
            own.get_mut(4..8)?.copy_from_slice(&at);
            decode(&own, self.format)
        } else {
            decode(self.data, self.format)
        };
        Some(picture.map(|p| fit(&p)))
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.places.size_hint()
    }
}

impl ExactSizeIterator for Pictures<'_> {}

pub fn image_pages(data: &[u8]) -> Result<Pictures<'_>, ImageError> {
    let format = image::guess_format(data).map_err(|_| ImageError::NotImage)?;
    let places = if format == ImageFormat::Tiff { tiff_places(data)? } else { vec![0] };
    Ok(Pictures { data, format, places: places.into_iter() })
}

/// Where the pages of a TIFF are described. A broken or hostile file may point back at a page that was already there.
fn tiff_places(data: &[u8]) -> Result<Vec<u32>, ImageError> {
    let little = data.starts_with(b"II");
    let word = |at: usize| -> Option<u32> {
        let b: [u8; 4] = data.get(at..at.checked_add(4)?)?.try_into().ok()?;
        Some(if little { u32::from_le_bytes(b) } else { u32::from_be_bytes(b) })
    };
    let after = |at: u32| -> Option<u32> {
        let start = usize::try_from(at).ok()?;
        let b: [u8; 2] = data.get(start..start.checked_add(2)?)?.try_into().ok()?;
        let count = usize::from(if little { u16::from_le_bytes(b) } else { u16::from_be_bytes(b) });
        word(start.checked_add(2 + count * 12)?)
    };
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    let mut at = word(4).filter(|at| *at != 0).ok_or(ImageError::NotImage)?;
    while at != 0 && seen.insert(at) {
        if out.len() == MAX_PAGES {
            return Err(ImageError::TooLarge);
        }
        out.push(at);
        at = after(at).unwrap_or(0);
    }
    Ok(out)
}

/// A Word page for every picture in the file, and how surely each was read.
pub fn image_document(
    data: &[u8],
    eyes: &mut Eyes,
    mut progress: impl FnMut(usize, usize) -> bool,
) -> Result<(Vec<Page>, Vec<f32>), ImageError> {
    let pictures = image_pages(data)?;
    let all = pictures.len();
    let (mut pages, mut sure) = (Vec::new(), Vec::new());
    for picture in pictures {
        let mut page = Page::default();
        sure.push(eyes.read(&picture?, &mut page).ok_or(ImageError::NotRead)?);
        pages.push(page);
        if !progress(pages.len(), all) {
            return Err(ImageError::Stopped);
        }
    }
    Ok((pages, sure))
}

fn limits() -> Limits {
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_BYTES);
    limits
}

fn failed(e: &image::ImageError) -> ImageError {
    if matches!(e, image::ImageError::Limits(_)) { ImageError::TooLarge } else { ImageError::NotImage }
}

fn decode(data: &[u8], format: ImageFormat) -> Result<Picture, ImageError> {
    let mut reader = ImageReader::with_format(Cursor::new(data), format);
    reader.limits(limits());
    let mut decoder = reader.into_decoder().map_err(|e| failed(&e))?;
    let turn = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    // The decoder counts only its own needs, not the finished picture.
    let mut room = limits();
    room.reserve(decoder.total_bytes()).map_err(|e| failed(&e))?;
    let mut image = DynamicImage::from_decoder(decoder).map_err(|e| failed(&e))?;
    image.apply_orientation(turn);
    Ok(flat(image))
}

/// Transparent places are paper.
fn flat(image: DynamicImage) -> Picture {
    let (width, height) = (image.width() as usize, image.height() as usize);
    let data = if matches!(image.color(), ColorType::Rgb8 | ColorType::L8) {
        image.into_rgb8().pixels().flat_map(|p| [p[2], p[1], p[0]]).collect()
    } else {
        let over = |v: u8, a: u8| (u32::from(v) * u32::from(a) / 255 + 255 - u32::from(a)) as u8;
        image.into_rgba8().pixels().flat_map(|p| [over(p[2], p[3]), over(p[1], p[3]), over(p[0], p[3])]).collect()
    };
    Picture { width, height, data }
}

/// So large that the longer side of A4 has 200 dots per inch.
fn fit(picture: &Picture) -> Picture {
    let (w, h) = (picture.width as f32, picture.height as f32);
    let sheet = if w > h { (SHEET.1, SHEET.0) } else { SHEET };
    let k = (sheet.0 * SCALE / w).min(sheet.1 * SCALE / h);
    if (k - 1.0).abs() < 0.02 {
        return picture.clone();
    }
    let (width, height) = (((w * k) as usize).max(32), ((h * k) as usize).max(32));
    picture.resized(width, height)
}

type Point = (f32, f32);

/// The sheet of a photo, cut out of the table it lies on and made straight. `None` when the picture is all sheet.
pub(crate) fn sheet(picture: &Picture) -> Option<Picture> {
    let corners = corners(picture)?;
    let side = |a: Point, b: Point| (a.0 - b.0).hypot(a.1 - b.1);
    let [a, b, c, d] = corners;
    let (mut w, mut h) = (side(a, b).max(side(d, c)), side(a, d).max(side(b, c)));
    // A sheet seen at an angle looks shorter than it is.
    let (long, short) = (w.max(h), w.min(h));
    if (long / short - SHEET.1 / SHEET.0).abs() < 0.16 {
        let k = SHEET.1 / SHEET.0;
        (w, h) = if w > h { (short * k, short) } else { (short, short * k) };
    }
    let k = SHEET.1 * SCALE / w.max(h);
    let (w, h) = ((w * k) as usize, (h * k) as usize);
    let map = projection([(0.0, 0.0), (w as f32, 0.0), (w as f32, h as f32), (0.0, h as f32)], corners)?;
    let mut out = Picture { width: w, height: h, data: vec![255; w * h * 3] };
    for y in 0..h {
        for x in 0..w {
            let (px, py) = (x as f64, y as f64);
            let z = map[6] * px + map[7] * py + 1.0;
            let at = ((map[0] * px + map[1] * py + map[2]) / z, (map[3] * px + map[4] * py + map[5]) / z);
            let c = picture.at(at.0 as f32, at.1 as f32);
            (0..3).for_each(|k| out.data[(y * w + x) * 3 + k] = c[k].round() as u8);
        }
    }
    Some(Paint::of(&out).evened(&out))
}

/// Where the points `from` go: eight numbers of a projection, found from four pairs.
fn projection(from: [Point; 4], to: [Point; 4]) -> Option<[f64; 8]> {
    let mut m = [[0f64; 9]; 8];
    for i in 0..4 {
        let (x, y) = (f64::from(from[i].0), f64::from(from[i].1));
        let (u, v) = (f64::from(to[i].0), f64::from(to[i].1));
        m[i * 2] = [x, y, 1.0, 0.0, 0.0, 0.0, -u * x, -u * y, u];
        m[i * 2 + 1] = [0.0, 0.0, 0.0, x, y, 1.0, -v * x, -v * y, v];
    }
    for i in 0..8 {
        let best = (i..8).max_by(|&a, &b| m[a][i].abs().total_cmp(&m[b][i].abs()))?;
        m.swap(i, best);
        let pivot = m[i];
        if pivot[i].abs() < 1e-9 {
            return None;
        }
        for (j, row) in m.iter_mut().enumerate() {
            if i != j {
                let k = row[i] / pivot[i];
                (i..9).for_each(|c| row[c] -= k * pivot[c]);
            }
        }
    }
    Some(std::array::from_fn(|i| m[i][8] / m[i][i]))
}

/// The four corners of the sheet: top left and on clockwise.
fn corners(picture: &Picture) -> Option<[Point; 4]> {
    let k = 400.0 / picture.width.max(picture.height) as f32;
    let (w, h) = ((picture.width as f32 * k) as usize, (picture.height as f32 * k) as usize);
    if w < 40 || h < 40 || k > 1.0 {
        return None;
    }
    let small = picture.resized(w, h);
    let grey: Vec<f32> = (0..w * h).map(|i| f32::from(small.grey(i % w, i / w)).max(8.0)).collect();
    let around = |from: &[f32], reach: usize, best: fn(f32, f32) -> f32| -> Vec<f32> {
        let near = |i: usize| {
            let (x, y) = (i % w, i / w);
            let rows = y.saturating_sub(reach)..=(y + reach).min(h - 1);
            rows.flat_map(move |y| (x.saturating_sub(reach)..=(x + reach).min(w - 1)).map(move |x| y * w + x))
        };
        (0..w * h).map(|i| near(i).map(|n| from[n]).fold(from[i], best)).collect()
    };
    // Letters go: every point takes the lightest value around it, then back.
    let clean = around(&around(&grey, 3, f32::max), 3, f32::min);
    // The edge of the paper is sharp, the edge of a shadow is soft.
    let (high, low) = (around(&clean, 2, f32::max), around(&clean, 2, f32::min));
    // The fold of a booklet is an edge too, so the largest sheet is taken, not the first one found.
    let found = [1.1, 1.18, 1.35, 1.6].into_iter().filter_map(|step| {
        let wall: Vec<bool> = high.iter().zip(&low).map(|(a, b)| a / b > step).collect();
        grown(&wall, &clean, w, h)
    });
    let four = found.max_by(|a, b| a.1.total_cmp(&b.1))?.0;
    let inset = 1.0;
    let middle = (four.iter().map(|p| p.0).sum::<f32>() / 4.0, four.iter().map(|p| p.1).sum::<f32>() / 4.0);
    Some(four.map(|p| {
        ((p.0 + 0.5 - inset * (p.0 - middle.0).signum()) / k, (p.1 + 0.5 - inset * (p.1 - middle.1).signum()) / k)
    }))
}

/// The sheet grows from the middle up to the walls: its corners and its share of the picture. `None` when what has
/// grown is not a sheet of paper.
fn grown(wall: &[bool], clean: &[f32], w: usize, h: usize) -> Option<([Point; 4], f32)> {
    let far = |i: usize| (i % w).abs_diff(w / 2) + (i / w).abs_diff(h / 2);
    let start = (0..w * h).filter(|&i| !wall[i]).min_by_key(|&i| far(i))?;
    let mut inner = vec![false; w * h];
    inner[start] = true;
    let mut queue = vec![start];
    while let Some(i) = queue.pop() {
        let (x, y) = (i % w, i / w);
        for (nx, ny) in [(x.wrapping_sub(1), y), (x + 1, y), (x, y.wrapping_sub(1)), (x, y + 1)] {
            if nx < w && ny < h && !inner[ny * w + nx] && !wall[ny * w + nx] {
                inner[ny * w + nx] = true;
                queue.push(ny * w + nx);
            }
        }
    }
    // A wall is two points thicker than the edge itself.
    let own: Vec<(f32, f32)> = (0..w * h)
        .filter(|i| {
            let (x, y) = (i % w, i / w);
            (y.saturating_sub(2)..=(y + 2).min(h - 1))
                .any(|y| (x.saturating_sub(2)..=(x + 2).min(w - 1)).any(|x| inner[y * w + x]))
        })
        .map(|i| ((i % w) as f32, (i / w) as f32))
        .collect();
    let edge = |p: &&(f32, f32)| p.0 < 1.0 || p.1 < 1.0 || p.0 > w as f32 - 2.0 || p.1 > h as f32 - 2.0;
    let touched = own.iter().filter(edge).count() as f32 / (2 * (w + h)) as f32;
    let share = own.len() as f32 / (w * h) as f32;
    if !(0.25..0.97).contains(&share) || touched > 0.35 {
        return None;
    }
    let corner = |key: fn(f32, f32) -> f32| own.iter().copied().max_by(|a, b| key(a.0, a.1).total_cmp(&key(b.0, b.1)));
    let four = [corner(|x, y| -x - y)?, corner(|x, y| x - y)?, corner(|x, y| x + y)?, corner(|x, y| y - x)?];
    // Around the sheet there is a table and not one more piece of paper.
    let mut parts = [(0.0, 0.0), (0.0, 0.0)];
    let mut mine = vec![false; w * h];
    own.iter().for_each(|p| mine[p.1 as usize * w + p.0 as usize] = true);
    for (v, own) in clean.iter().zip(&mine) {
        let part = &mut parts[usize::from(*own)];
        *part = (part.0 + v, part.1 + 1.0);
    }
    let bright = parts[1].0 / parts[1].1 * 0.85;
    let paper = clean.iter().zip(&mine).filter(|(v, own)| !**own && **v > bright).count();
    if paper as f32 > 0.4 * parts[0].1 || paper as f32 > 0.3 * parts[1].1 {
        return None;
    }
    // The four corners must hold about as much as was found.
    let twice: f32 = (0..4).map(|i| four[i].0 * four[(i + 1) % 4].1 - four[(i + 1) % 4].0 * four[i].1).sum();
    (0.9..1.12).contains(&(own.len() as f32 / (twice / 2.0).max(1.0))).then_some((four, share))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(format: ImageFormat, w: u32, h: u32) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        let image = image::RgbImage::from_fn(w, h, |x, _| image::Rgb(if x < w / 2 { [250, 0, 0] } else { [255; 3] }));
        DynamicImage::ImageRgb8(image).write_to(&mut out, format).unwrap();
        out.into_inner()
    }

    #[test]
    fn every_kind_of_picture_becomes_a_sheet() {
        for f in [ImageFormat::Png, ImageFormat::Jpeg, ImageFormat::Bmp, ImageFormat::Tiff, ImageFormat::WebP] {
            let data = write(f, 300, 420);
            let mut pages = image_pages(&data).unwrap();
            assert_eq!(pages.len(), 1, "{f:?}");
            let p = pages.next().unwrap().unwrap();
            assert!((p.height as f32 - 842.0 * SCALE).abs() < 40.0, "{f:?} {}", p.height);
            // Blue, green, red.
            assert!(p.data[p.width * 3 * 100 + 30 + 2] > 200 && p.data[p.width * 3 * 100 + 30] < 60);
        }
        assert_eq!(image_pages(b"not a picture").err(), Some(ImageError::NotImage));
        let cut = &write(ImageFormat::Png, 30, 42)[..60];
        assert_eq!(image_pages(cut).unwrap().next().unwrap().err(), Some(ImageError::NotImage));
    }

    #[test]
    fn a_tiff_with_pages_in_a_circle_ends() {
        let mut data = write(ImageFormat::Tiff, 30, 42);
        assert!(data.starts_with(b"II"));
        let first = u32::from_le_bytes(data[4..8].try_into().unwrap());
        let start = first as usize;
        let count = usize::from(u16::from_le_bytes(data[start..start + 2].try_into().unwrap()));
        let next = start + 2 + count * 12;
        // A second page with the same description, and after it the first one again.
        if data.len() % 2 == 1 {
            data.push(0);
        }
        let second = data.len() as u32;
        let copy = data[start..next].to_vec();
        data.extend(copy);
        data.extend(first.to_le_bytes());
        data[next..next + 4].copy_from_slice(&second.to_le_bytes());
        let pages = image_pages(&data).unwrap();
        assert_eq!(pages.len(), 2);
        assert!(pages.into_iter().all(|p| p.is_ok()));
    }

    #[test]
    fn a_photographed_sheet_is_cut_out_and_straightened() {
        let (w, h) = (900usize, 1200usize);
        let real = [(150.0, 100.0), (780.0, 160.0), (820.0, 1100.0), (90.0, 1050.0)];
        let back = projection(real, [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)]).unwrap();
        let mut p = Picture { width: w, height: h, data: vec![60; w * h * 3] };
        for y in 0..h {
            for x in 0..w {
                let (px, py) = (x as f64, y as f64);
                let z = back[6] * px + back[7] * py + 1.0;
                let u = (back[0] * px + back[1] * py + back[2]) / z;
                let v = (back[3] * px + back[4] * py + back[5]) / z;
                if (0.0..1.0).contains(&u) && (0.0..1.0).contains(&v) {
                    // A black band across the middle of the sheet, and a soft shadow.
                    let ink = (0.495..0.505).contains(&v) && (0.1..0.9).contains(&u);
                    let light = 230.0 - 90.0 * u;
                    p.data[(y * w + x) * 3..][..3].fill(if ink { 20 } else { light as u8 });
                }
            }
        }
        let found = corners(&p).unwrap();
        for (a, b) in found.iter().zip(real) {
            assert!((a.0 - b.0).abs() < 14.0 && (a.1 - b.1).abs() < 14.0, "{found:?}");
        }
        let flat = sheet(&p).unwrap();
        let row = |x: usize| (0..flat.height).find(|&y| flat.grey(x, y) < 70).unwrap() as f32 / flat.height as f32;
        assert!((row(flat.width / 5) - row(flat.width * 4 / 5)).abs() < 0.01);
        // A scan has no table around it.
        let blank = Picture { width: w, height: h, data: vec![250; w * h * 3] };
        assert!(sheet(&blank).is_none());
    }

    #[test]
    fn a_small_file_with_a_huge_picture_is_refused_before_it_takes_memory() {
        let chunk = |name: &[u8], data: &[u8]| {
            let body = [name, data].concat();
            let sum = body.iter().fold(u32::MAX, |c, &b| {
                (0..8).fold(c ^ u32::from(b), |c, _| (c >> 1) ^ if c & 1 == 1 { 0xedb8_8320 } else { 0 })
            });
            [&(data.len() as u32).to_be_bytes()[..], &body, &(!sum).to_be_bytes()].concat()
        };
        let side = 20_000u32.to_be_bytes();
        // Four channels of 16 bits: 3.2 GB when unpacked.
        let head = chunk(b"IHDR", &[&side[..], &side, &[16, 6, 0, 0, 0]].concat());
        let file = [&b"\x89PNG\r\n\x1a\n"[..], &head, &chunk(b"IDAT", &[0x78, 0x9c]), &chunk(b"IEND", &[])].concat();
        assert!(matches!(decode(&file, ImageFormat::Png), Err(ImageError::TooLarge)));
    }
}
