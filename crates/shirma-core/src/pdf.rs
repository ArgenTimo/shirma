//! Reading PDF: letters with their place on the sheet, lines and pictures. `layout` builds paragraphs and tables.
//!
//! The file is parsed by PDFium, a separate library next to the program. It does not run scripts inside the PDF.
#![allow(unsafe_code)]

use crate::ocr::{Picture, SCALE};
use libloading::Library;
use std::ffi::{c_int, c_uint, c_ulong, c_void};
use std::path::Path;
use std::sync::{Mutex, PoisonError};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PdfError {
    /// The library is missing or is the wrong one.
    NoLibrary,
    Password,
    NotPdf,
    TooLarge,
}

/// A letter on the sheet. The origin is at the top left, the unit is a point.
#[derive(Debug, Clone, PartialEq)]
pub struct Glyph {
    pub ch: char,
    pub left: f32,
    pub right: f32,
    pub base: f32,
    pub size: f32,
    pub bold: bool,
    pub italic: bool,
    pub font: &'static str,
    /// There was a space before the letter in the file.
    pub gap: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Quality {
    #[default]
    Text,
    /// A picture instead of text.
    Scan,
    /// There are letters, but they are garbage.
    Broken,
    /// Read from an image.
    Seen,
}

#[derive(Debug, Clone, Default)]
pub struct Page {
    pub width: f32,
    pub height: f32,
    pub glyphs: Vec<Glyph>,
    /// Rotated text: its order is taken from the file.
    pub turned: Vec<String>,
    /// Horizontal and vertical lines; their thickness is zero.
    pub lines: Vec<Rect>,
    pub images: Vec<Rect>,
    pub quality: Quality,
}

/// The longest side of the page image, in pixels.
const MAX_SIDE: f32 = 3400.0;
const MAX_PAGES: i32 = 2000;
const MAX_GLYPHS: usize = 20_000_000;
const MAX_OBJECTS: usize = 200_000;
/// PDFium cannot work from several threads.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

type Handle = *mut c_void;

#[repr(C)]
struct Config {
    version: c_int,
    fonts: *const *const u8,
    isolate: *mut c_void,
    slot: c_uint,
    platform: *mut c_void,
    renderer: c_int,
    font_library: c_int,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Matrix {
    a: f32,
    b: f32,
    c: f32,
    d: f32,
    e: f32,
    f: f32,
}

impl Matrix {
    const ONE: Self = Self { a: 1.0, b: 0.0, c: 0.0, d: 1.0, e: 0.0, f: 0.0 };

    fn apply(&self, x: f32, y: f32) -> (f32, f32) {
        (self.a * x + self.c * y + self.e, self.b * x + self.d * y + self.f)
    }

    /// First `self`, then `outer`.
    fn then(&self, outer: &Self) -> Self {
        let (a, b) = (self.a * outer.a + self.b * outer.c, self.a * outer.b + self.b * outer.d);
        let (c, d) = (self.c * outer.a + self.d * outer.c, self.c * outer.b + self.d * outer.d);
        let (e, f) = outer.apply(self.e, self.f);
        Self { a, b, c, d, e, f }
    }
}

#[repr(C)]
#[derive(Default)]
struct LooseBox {
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
}

macro_rules! functions {
    ($($field:ident = $name:literal : fn($($arg:ty),*) $(-> $ret:ty)?;)*) => {
        struct Api { $($field: unsafe extern "C" fn($($arg),*) $(-> $ret)?,)* _library: Library }
        impl Api {
            fn load(path: &Path) -> Result<Self, PdfError> {
                // SAFETY: the program supplies the path to its own library; types are checked against the PDFium headers.
                unsafe {
                    let library = Library::new(path).map_err(|_| PdfError::NoLibrary)?;
                    $(let $field = *library.get::<unsafe extern "C" fn($($arg),*) $(-> $ret)?>($name)
                        .map_err(|_| PdfError::NoLibrary)?;)*
                    Ok(Self { $($field,)* _library: library })
                }
            }
        }
    };
}

functions! {
    init = b"FPDF_InitLibraryWithConfig": fn(*const Config);
    destroy = b"FPDF_DestroyLibrary": fn();
    open = b"FPDF_LoadMemDocument64": fn(*const c_void, usize, *const u8) -> Handle;
    error = b"FPDF_GetLastError": fn() -> c_ulong;
    close = b"FPDF_CloseDocument": fn(Handle);
    page_count = b"FPDF_GetPageCount": fn(Handle) -> c_int;
    page = b"FPDF_LoadPage": fn(Handle, c_int) -> Handle;
    close_page = b"FPDF_ClosePage": fn(Handle);
    width = b"FPDF_GetPageWidthF": fn(Handle) -> f32;
    height = b"FPDF_GetPageHeightF": fn(Handle) -> f32;
    flatten = b"FPDFPage_Flatten": fn(Handle, c_int) -> c_int;
    to_device = b"FPDF_PageToDevice": fn(Handle, c_int, c_int, c_int, c_int, c_int, f64, f64, *mut c_int, *mut c_int) -> c_int;
    text = b"FPDFText_LoadPage": fn(Handle) -> Handle;
    close_text = b"FPDFText_ClosePage": fn(Handle);
    chars = b"FPDFText_CountChars": fn(Handle) -> c_int;
    unicode = b"FPDFText_GetUnicode": fn(Handle, c_int) -> c_uint;
    unmapped = b"FPDFText_HasUnicodeMapError": fn(Handle, c_int) -> c_int;
    loose = b"FPDFText_GetLooseCharBox": fn(Handle, c_int, *mut LooseBox) -> c_int;
    origin = b"FPDFText_GetCharOrigin": fn(Handle, c_int, *mut f64, *mut f64) -> c_int;
    font_size = b"FPDFText_GetFontSize": fn(Handle, c_int) -> f64;
    weight = b"FPDFText_GetFontWeight": fn(Handle, c_int) -> c_int;
    font = b"FPDFText_GetFontInfo": fn(Handle, c_int, *mut c_void, c_ulong, *mut c_int) -> c_ulong;
    matrix = b"FPDFText_GetMatrix": fn(Handle, c_int, *mut Matrix) -> c_int;
    text_object = b"FPDFText_GetTextObject": fn(Handle, c_int) -> Handle;
    render_mode = b"FPDFTextObj_GetTextRenderMode": fn(Handle) -> c_int;
    objects = b"FPDFPage_CountObjects": fn(Handle) -> c_int;
    object = b"FPDFPage_GetObject": fn(Handle, c_int) -> Handle;
    kind = b"FPDFPageObj_GetType": fn(Handle) -> c_int;
    object_matrix = b"FPDFPageObj_GetMatrix": fn(Handle, *mut Matrix) -> c_int;
    draw_mode = b"FPDFPath_GetDrawMode": fn(Handle, *mut c_int, *mut c_int) -> c_int;
    form_objects = b"FPDFFormObj_CountObjects": fn(Handle) -> c_int;
    form_object = b"FPDFFormObj_GetObject": fn(Handle, c_ulong) -> Handle;
    segments = b"FPDFPath_CountSegments": fn(Handle) -> c_int;
    segment = b"FPDFPath_GetPathSegment": fn(Handle, c_int) -> Handle;
    point = b"FPDFPathSegment_GetPoint": fn(Handle, *mut f32, *mut f32) -> c_int;
    segment_kind = b"FPDFPathSegment_GetType": fn(Handle) -> c_int;
    closes = b"FPDFPathSegment_GetClose": fn(Handle) -> c_int;
    bitmap = b"FPDFBitmap_Create": fn(c_int, c_int, c_int) -> Handle;
    fill = b"FPDFBitmap_FillRect": fn(Handle, c_int, c_int, c_int, c_int, c_ulong) -> c_int;
    render = b"FPDF_RenderPageBitmap": fn(Handle, Handle, c_int, c_int, c_int, c_int, c_int, c_int);
    buffer = b"FPDFBitmap_GetBuffer": fn(Handle) -> *mut c_void;
    stride = b"FPDFBitmap_GetStride": fn(Handle) -> c_int;
    close_bitmap = b"FPDFBitmap_Destroy": fn(Handle);
}

/// All pages in order. `see` reads the image of a page that has no reliable text.
/// `progress` gets the number of the finished page and the page count; `false` stops reading.
pub fn read(
    library: &Path,
    data: &[u8],
    mut see: impl FnMut(&Picture, &mut Page),
    mut progress: impl FnMut(usize, usize) -> bool,
) -> Result<Vec<Page>, PdfError> {
    let _guard = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
    let api = Api::load(library)?;
    let config = Config {
        version: 2,
        fonts: std::ptr::null(),
        isolate: std::ptr::null_mut(),
        slot: 0,
        platform: std::ptr::null_mut(),
        renderer: 0,
        font_library: 0,
    };
    // SAFETY: calls are made in the order PDFium requires; `data` outlives the document.
    unsafe {
        (api.init)(&raw const config);
        let document = (api.open)(data.as_ptr().cast(), data.len(), std::ptr::null());
        let result = if document.is_null() {
            // 4 is a password, 5 is unknown protection.
            Err(if matches!((api.error)(), 4 | 5) { PdfError::Password } else { PdfError::NotPdf })
        } else {
            let pages = api.pages(document, &mut see, &mut progress);
            (api.close)(document);
            pages
        };
        (api.destroy)();
        result
    }
}

impl Api {
    unsafe fn pages(
        &self,
        document: Handle,
        see: &mut impl FnMut(&Picture, &mut Page),
        progress: &mut impl FnMut(usize, usize) -> bool,
    ) -> Result<Vec<Page>, PdfError> {
        // SAFETY: the pointers have just come from PDFium and are closed right here.
        unsafe {
            let count = (self.page_count)(document);
            if count > MAX_PAGES {
                return Err(PdfError::TooLarge);
            }
            let mut out = Vec::new();
            let mut left = MAX_GLYPHS;
            for n in 0..count {
                let mut page = (self.page)(document, n);
                if page.is_null() {
                    return Err(PdfError::NotPdf);
                }
                // Form fields and annotations become ordinary page text; otherwise they would be lost.
                if (self.flatten)(page, 1) == 1 {
                    (self.close_page)(page);
                    page = (self.page)(document, n);
                    if page.is_null() {
                        return Err(PdfError::NotPdf);
                    }
                }
                let mut result = self.one(page);
                if result.quality != Quality::Text
                    && let Some(picture) = self.picture(page)
                {
                    see(&picture, &mut result);
                }
                (self.close_page)(page);
                left = left.checked_sub(result.glyphs.len()).ok_or(PdfError::TooLarge)?;
                out.push(result);
                if !progress(out.len(), count.unsigned_abs() as usize) {
                    break;
                }
            }
            if out.is_empty() { Err(PdfError::NotPdf) } else { Ok(out) }
        }
    }

    /// Draws the page the way a person sees it.
    unsafe fn picture(&self, page: Handle) -> Option<Picture> {
        // SAFETY: buffer sizes come from PDFium itself; the bitmap is closed before returning.
        unsafe {
            let (width, height) = ((self.width)(page), (self.height)(page));
            // A large sheet is shrunk so as not to take all the memory; the scale stays uniform for `ocr`.
            let k = (MAX_SIDE / width.max(height)).min(SCALE);
            let (w, h) = ((width * k) as c_int, (height * k) as c_int);
            if w < 8 || h < 8 {
                return None;
            }
            let bitmap = (self.bitmap)(w, h, 0);
            if bitmap.is_null() {
                return None;
            }
            (self.fill)(bitmap, 0, 0, w, h, 0xFFFF_FFFF);
            (self.render)(bitmap, page, 0, 0, w, h, 0, 1);
            let (start, stride) = ((self.buffer)(bitmap).cast::<u8>(), (self.stride)(bitmap));
            let (w, h, stride) = (w.unsigned_abs() as usize, h.unsigned_abs() as usize, stride.unsigned_abs() as usize);
            let picture = (!start.is_null() && stride >= w * 4).then(|| {
                let all = std::slice::from_raw_parts(start, stride * h);
                let data = all
                    .chunks_exact(stride)
                    .flat_map(|row| row[..w * 4].as_chunks::<4>().0)
                    .flat_map(|p| [p[0], p[1], p[2]]);
                Picture { width: w, height: h, data: data.collect() }
            });
            (self.close_bitmap)(bitmap);
            picture
        }
    }

    unsafe fn one(&self, page: Handle) -> Page {
        // SAFETY: `page` is open; letter indexes come from this same page's counter.
        unsafe {
            let (width, height) = ((self.width)(page), (self.height)(page));
            let mut out = Page { width, height, ..Page::default() };
            // PDFium accounts for rotation and cropping itself. It counts in integers, so we use hundredths of a point.
            let place = |x: f32, y: f32| {
                let (mut dx, mut dy) = (0, 0);
                let size = |v: f32| (v * 100.0) as c_int;
                (self.to_device)(
                    page,
                    0,
                    0,
                    size(width),
                    size(height),
                    0,
                    x.into(),
                    y.into(),
                    &raw mut dx,
                    &raw mut dy,
                );
                (dx as f32 / 100.0, dy as f32 / 100.0)
            };
            let text = (self.text)(page);
            let mut hidden = 0usize;
            let mut bad = 0usize;
            if !text.is_null() {
                let mut gap = false;
                let mut turned_run = false;
                for i in 0..(self.chars)(text) {
                    let code = (self.unicode)(text, i);
                    let ch = char::from_u32(code).unwrap_or('\u{FFFD}');
                    if ch.is_whitespace() {
                        gap = true;
                        continue;
                    }
                    if matches!(code, 0xE000..=0xF8FF | 0xFFFD | 0) || (self.unmapped)(text, i) == 1 {
                        bad += 1;
                    }
                    let object = (self.text_object)(text, i);
                    // 3 is invisible text: this is how recognised text is placed under a scan.
                    if !object.is_null() && (self.render_mode)(object) == 3 {
                        hidden += 1;
                    }
                    // PDFium marks end-of-line hyphenation with a special character.
                    let ch = if code == 2 { '\u{AD}' } else { ch };
                    if ch.is_control() {
                        continue;
                    }
                    let mut b = LooseBox::default();
                    let (mut x, mut y) = (0.0, 0.0);
                    let mut m = Matrix::ONE;
                    (self.loose)(text, i, &raw mut b);
                    (self.origin)(text, i, &raw mut x, &raw mut y);
                    (self.matrix)(text, i, &raw mut m);
                    let (x0, y0) = place(b.left, b.bottom);
                    let (x1, y1) = place(b.right, b.top);
                    let (_, base) = place(x as f32, y as f32);
                    // Which way the line runs on the sheet: to the right or sideways.
                    let (ox, oy) = place(x as f32, y as f32);
                    let long = m.a.hypot(m.b).max(1e-6);
                    let (ax, ay) = place(x as f32 + m.a / long * 100.0, y as f32 + m.b / long * 100.0);
                    if (ay - oy).abs() > (ax - ox).abs() * 0.2 || ax < ox {
                        if !turned_run {
                            out.turned.push(String::new());
                        }
                        turned_run = true;
                        if let Some(last) = out.turned.last_mut() {
                            if gap && !last.is_empty() {
                                last.push(' ');
                            }
                            last.push(ch);
                        }
                        gap = false;
                        continue;
                    }
                    turned_run = false;
                    let size = (self.font_size)(text, i) as f32 * m.c.hypot(m.d);
                    let (font, bold, italic) = self.face(text, i);
                    // Letters of one font come in a row in the file and the dots between them separately, so a space
                    // is trusted only if there really is room between these letters on the sheet: «г. Минск».
                    let near = out.glyphs.last().is_some_and(|p| {
                        let room = x0.min(x1) - p.right;
                        (p.base - base).abs() < 1.0 && room > 0.05 * size && room < size
                    });
                    let space = std::mem::take(&mut gap) && near;
                    out.glyphs.push(Glyph {
                        ch,
                        left: x0.min(x1),
                        right: x0.max(x1),
                        base,
                        size: if size > 0.5 { size } else { (y0 - y1).abs() },
                        bold,
                        italic,
                        font,
                        gap: space,
                    });
                }
                (self.close_text)(text);
            }
            let mut left = MAX_OBJECTS;
            for i in 0..(self.objects)(page) {
                self.shape((self.object)(page, i), &Matrix::ONE, 0, &mut left, &place, &mut out);
            }
            out.quality = quality(&out, hidden, bad);
            out
        }
    }

    unsafe fn face(&self, text: Handle, i: c_int) -> (&'static str, bool, bool) {
        let mut name = [0u8; 128];
        let mut flags = 0;
        // SAFETY: the buffer length is passed along with it; PDFium writes nothing beyond it.
        let (len, weight) = unsafe {
            let n = (self.font)(text, i, name.as_mut_ptr().cast(), name.len() as c_ulong, &raw mut flags);
            (n as usize, (self.weight)(text, i))
        };
        let name = if len <= name.len() { &name[..len] } else { &[] };
        let name = String::from_utf8_lossy(name).to_lowercase();
        let has = |list: &[&str]| list.iter().any(|n| name.contains(n));
        let font = if has(&["courier", "mono", "consolas"]) || flags & 1 != 0 {
            "Courier New"
        } else if has(&["calibri", "carlito"]) {
            "Calibri"
        } else if has(&["cambria", "caladea"]) {
            "Cambria"
        } else if has(&["arial", "helvetica", "sans", "verdana", "tahoma", "segoe"]) {
            "Arial"
        } else if has(&["times", "serif", "roman", "georgia", "garamond"]) || flags & 2 != 0 {
            "Times New Roman"
        } else {
            "Arial"
        };
        (font, weight >= 600 || has(&["bold", "black", "heavy"]), has(&["italic", "oblique"]) || flags & 64 != 0)
    }

    unsafe fn shape(
        &self,
        object: Handle,
        outer: &Matrix,
        depth: usize,
        left: &mut usize,
        place: &impl Fn(f32, f32) -> (f32, f32),
        out: &mut Page,
    ) {
        if object.is_null() || depth > 8 || *left == 0 {
            return;
        }
        *left -= 1;
        // SAFETY: `object` belongs to an open page; part indexes come from its own counters.
        unsafe {
            let mut own = Matrix::ONE;
            (self.object_matrix)(object, &raw mut own);
            let m = own.then(outer);
            let at = |x: f32, y: f32| {
                let (x, y) = m.apply(x, y);
                place(x, y)
            };
            match (self.kind)(object) {
                2 => {
                    let (mut fill, mut stroke) = (0, 0);
                    (self.draw_mode)(object, &raw mut fill, &raw mut stroke);
                    if fill == 0 && stroke == 0 {
                        return;
                    }
                    let mut path = Vec::new();
                    let (mut start, mut last) = ((0.0, 0.0), (0.0, 0.0));
                    for i in 0..(self.segments)(object) {
                        let s = (self.segment)(object, i);
                        let (mut x, mut y) = (0.0, 0.0);
                        if s.is_null() || (self.point)(s, &raw mut x, &raw mut y) == 0 {
                            continue;
                        }
                        let p = at(x, y);
                        match (self.segment_kind)(s) {
                            2 => start = p,
                            0 => path.push((last, p)),
                            _ => {}
                        }
                        last = p;
                        if (self.closes)(s) == 1 {
                            path.push((last, start));
                            last = start;
                        }
                    }
                    let xs = || path.iter().flat_map(|(a, b)| [a.0, b.0]);
                    let ys = || path.iter().flat_map(|(a, b)| [a.1, b.1]);
                    let wide = xs().fold(f32::MIN, f32::max) - xs().fold(f32::MAX, f32::min);
                    let high = ys().fold(f32::MIN, f32::max) - ys().fold(f32::MAX, f32::min);
                    // A fill without a stroke is a background. A thin fill is a drawn line.
                    if stroke == 0 && wide.min(high) > 3.0 {
                        return;
                    }
                    for (a, b) in path {
                        let (dx, dy) = ((a.0 - b.0).abs(), (a.1 - b.1).abs());
                        let r =
                            Rect { left: a.0.min(b.0), right: a.0.max(b.0), top: a.1.min(b.1), bottom: a.1.max(b.1) };
                        if dy < 0.7 && dx > 4.0 {
                            out.lines.push(Rect { bottom: r.top, ..r });
                        } else if dx < 0.7 && dy > 4.0 {
                            out.lines.push(Rect { right: r.left, ..r });
                        }
                    }
                }
                // A picture takes up the unit square of its matrix.
                3 => {
                    let corners = [at(0.0, 0.0), at(1.0, 0.0), at(0.0, 1.0), at(1.0, 1.0)];
                    let side = |f: fn(f32, f32) -> f32, from: f32, x: bool| {
                        corners.iter().map(|c| if x { c.0 } else { c.1 }).fold(from, f)
                    };
                    out.images.push(Rect {
                        left: side(f32::min, f32::MAX, true),
                        right: side(f32::max, f32::MIN, true),
                        top: side(f32::min, f32::MAX, false),
                        bottom: side(f32::max, f32::MIN, false),
                    });
                }
                5 => {
                    for i in 0..(self.form_objects)(object) {
                        let part = (self.form_object)(object, c_ulong::from(i.unsigned_abs()));
                        self.shape(part, &m, depth + 1, left, place, out);
                    }
                }
                _ => {}
            }
        }
    }
}

/// Whether the page text can be trusted. If in doubt, no: a missed name is worse than an extra refusal.
fn quality(page: &Page, hidden: usize, bad: usize) -> Quality {
    let count = page.glyphs.len();
    let area: f32 = page
        .images
        .iter()
        .map(|r| {
            let wide = r.right.min(page.width) - r.left.max(0.0);
            let high = r.bottom.min(page.height) - r.top.max(0.0);
            wide.max(0.0) * high.max(0.0)
        })
        .sum();
    let pictured = area > page.width * page.height * 0.5;
    if hidden > 0 || pictured || count == 0 && page.turned.is_empty() && !page.images.is_empty() {
        return Quality::Scan;
    }
    let letters = page.glyphs.iter().filter(|g| g.ch.is_alphabetic()).count();
    // "Äîãîâîð": Cyrillic written as Latin with the wrong character table.
    let foreign = page.glyphs.iter().filter(|g| ('\u{A1}'..='\u{FF}').contains(&g.ch) && g.ch.is_alphabetic()).count();
    if bad * 50 > count || foreign * 3 > letters { Quality::Broken } else { Quality::Text }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(text: &str) -> Page {
        let glyph = |ch| Glyph {
            ch,
            left: 0.0,
            right: 5.0,
            base: 10.0,
            size: 10.0,
            bold: false,
            italic: false,
            font: "Arial",
            gap: false,
        };
        Page { width: 600.0, height: 800.0, glyphs: text.chars().map(glyph).collect(), ..Page::default() }
    }

    #[test]
    fn unreliable_text_is_not_trusted() {
        assert_eq!(quality(&page("Договор"), 0, 0), Quality::Text);
        assert_eq!(quality(&page("Perché la società è già"), 0, 0), Quality::Text);
        assert_eq!(quality(&page("Äîãîâîð"), 0, 0), Quality::Broken);
        assert_eq!(quality(&page("Договор"), 0, 2), Quality::Broken);
        assert_eq!(quality(&page("Договор"), 7, 0), Quality::Scan);
        let whole = Rect { left: 0.0, top: 0.0, right: 600.0, bottom: 700.0 };
        assert_eq!(quality(&Page { images: vec![whole], ..page("Договор") }, 0, 0), Quality::Scan);
    }

    #[test]
    fn missing_library_is_reported() {
        assert_eq!(read(Path::new("/нет/такой.so"), b"", |_, _| (), |_, _| true).unwrap_err(), PdfError::NoLibrary);
    }
}
