//! Reading PDF: letters with their place on the sheet, lines and pictures. `layout` builds paragraphs and tables.
//!
//! The file is parsed by PDFium, a separate library next to the program. It does not run scripts inside the PDF.
#![allow(unsafe_code)]

use crate::blocks::{Color, Format, Style};
use crate::fonts;
use crate::ocr::{Picture, SCALE};
use libloading::Library;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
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
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Glyph {
    pub ch: char,
    pub left: f32,
    pub right: f32,
    pub base: f32,
    pub size: f32,
    pub bold: bool,
    pub italic: bool,
    #[serde(deserialize_with = "font_name")]
    pub font: FontName,
    /// There was a space before the letter in the file.
    pub gap: bool,
    /// `None` is black.
    pub color: Option<[u8; 3]>,
    /// The paragraph the file itself names for this letter; 0 when it does not.
    pub tag: u32,
    /// The number of the letter in the file, from 1: neighbours by number were written one after another.
    pub order: u32,
    /// How much wider the letter is than in `font`; 0 is not known.
    pub stretch: f32,
    /// Extra room after the letter.
    pub track: f32,
}

/// Under a name of its own: serde would take a plain `&'static str` for text borrowed from the saved page.
pub type FontName = &'static str;

/// A page that was saved comes back with the same few font names, so nothing is allocated twice.
pub(crate) fn font_name<'de, D: serde::Deserializer<'de>>(from: D) -> Result<FontName, D::Error> {
    static NAMES: Mutex<BTreeSet<&'static str>> = Mutex::new(BTreeSet::new());
    let name = String::deserialize(from)?;
    let mut names = NAMES.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(known) = names.get(name.as_str()) {
        return Ok(known);
    }
    let name: &'static str = Box::leak(name.into_boxed_str());
    names.insert(name);
    Ok(name)
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
pub struct Rect {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl Rect {
    pub(crate) fn width(&self) -> f32 {
        self.right - self.left
    }
    pub(crate) fn height(&self) -> f32 {
        self.bottom - self.top
    }
    pub(crate) fn has(&self, x: f32, y: f32) -> bool {
        x >= self.left && x <= self.right && y >= self.top && y <= self.bottom
    }
    /// Whether `other` lies inside, give or take `slack`.
    pub(crate) fn holds(&self, other: &Self, slack: f32) -> bool {
        other.left >= self.left - slack
            && other.right <= self.right + slack
            && other.top >= self.top - slack
            && other.bottom <= self.bottom + slack
    }
    pub(crate) fn union(&self, other: &Self) -> Self {
        Self {
            left: self.left.min(other.left),
            top: self.top.min(other.top),
            right: self.right.max(other.right),
            bottom: self.bottom.max(other.bottom),
        }
    }
}

/// How a line of the page is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub(crate) struct Pen {
    pub width: f32,
    pub color: Color,
    /// How long the strokes of a broken line are and the room between them. 0: a solid line.
    #[serde(default, skip_serializing_if = "is_solid")]
    pub dash: [f32; 2],
}

impl Default for Pen {
    fn default() -> Self {
        Self { width: 0.5, color: [0, 0, 0], dash: [0.0; 2] }
    }
}

fn is_solid(dash: &[f32; 2]) -> bool {
    dash[0] <= 0.0 || dash[1] <= 0.0
}

/// A picture or a drawing cut out of the page without the text over it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Art {
    pub rect: Rect,
    #[serde(with = "crate::blocks::bytes")]
    pub bytes: Vec<u8>,
    pub format: Format,
    /// What `Page::read_pictures` found written in it: this goes to the document in place of the picture.
    #[serde(default)]
    pub text: Vec<crate::blocks::Block>,
    /// How sure the reading of `text` is. Pages saved by older versions do not say it.
    #[serde(default)]
    pub sure: Option<f32>,
}

/// Text that runs up or down the sheet.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Aside {
    pub text: String,
    pub rect: Rect,
    pub size: f32,
    pub up: bool,
    /// How wide its letters are against those of the font Word will use. 0: not measured.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub stretch: f32,
}

#[allow(clippy::trivially_copy_pass_by_ref)] // serde wants it so
fn is_zero(v: &f32) -> bool {
    *v == 0.0
}

/// A letter that does not stand upright, or stands on a curve.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Loose {
    /// U+FFFD when the file does not tell which letter it is: only its picture can be trusted.
    pub ch: char,
    /// Where it begins on its base line, from the left top corner of the sheet.
    pub at: [f32; 2],
    /// Which way its line runs, in degrees clockwise as seen on the sheet, over -180 and up to 180: 0 is an ordinary
    /// line, 90 runs down, -90 runs up, 180 stands on its head.
    pub angle: f32,
    /// To the next letter along the line, without extra room.
    pub width: f32,
    /// Size, font and colour.
    pub style: Style,
    /// There was a space before the letter in the file.
    pub gap: bool,
    /// The number of the letter, counted together with `Glyph::order`. On a curve the numbers may go back a little.
    pub order: u32,
}

/// Where the file itself puts a paragraph in a table: the table, the row, the column and how many of them it takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub(crate) struct Slot {
    pub table: u32,
    pub row: u32,
    pub col: u32,
    pub rows: u32,
    pub cols: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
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

/// Saved page by page while a document is read: everything inside must be serialisable.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Page {
    pub width: f32,
    pub height: f32,
    pub glyphs: Vec<Glyph>,
    /// Rotated text: its order is taken from the file.
    pub turned: Vec<String>,
    /// Horizontal and vertical lines; their thickness is zero.
    pub lines: Vec<Rect>,
    /// How each of the `lines` is drawn; a missing one is thin and black.
    pub(crate) pens: Vec<Pen>,
    /// Coloured backgrounds.
    pub(crate) fills: Vec<(Rect, Color)>,
    /// Places of pictures on a page that has no reliable text.
    pub images: Vec<Rect>,
    /// Pictures of a page with reliable text.
    pub(crate) art: Vec<Art>,
    /// The same as `turned`, with the place.
    pub(crate) aside: Vec<Aside>,
    /// Every letter that is not in `glyphs` because of its direction, and also the slightly slanted ones that are.
    /// In the order of the file. Pages saved by older versions have none.
    #[serde(default)]
    pub(crate) loose: Vec<Loose>,
    /// For the paragraph `tag` of a letter: its cell, at `tag - 1`.
    pub(crate) slots: Vec<Option<Slot>>,
    /// Text that is in the file but not seen on the page, for example put under a scan by another program.
    pub(crate) hidden: Vec<Glyph>,
    pub quality: Quality,
    /// Already laid out, with the margins (left, right, top, bottom): the letters are not looked at.
    pub(crate) blocks: Option<(Vec<crate::blocks::Block>, [f32; 4])>,
    /// The same as the text form needs it, where that differs: see `scan_page::for_text`.
    #[serde(default)]
    pub(crate) unstamped: Option<(Vec<crate::blocks::Block>, [f32; 4])>,
    /// The sheet was cut out, turned or straightened so much that places on it do not fit the picture it was read from.
    #[serde(default)]
    pub(crate) moved: bool,
    /// Pictures that may hold text, by their number in `art`. Not kept: they are large.
    #[serde(skip)]
    pub(crate) papers: Vec<Paper>,
}

/// A picture that may hold text and its number in `art`.
#[derive(Clone)]
pub(crate) struct Paper(usize, Picture);

/// Only the size: what is in the picture must not get into a log.
impl std::fmt::Debug for Paper {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "picture {}: {}×{}", self.0, self.1.width, self.1.height)
    }
}

impl Page {
    /// Are there pictures for `read_pictures`? Recognition is loaded only for them.
    pub fn has_papers(&self) -> bool {
        !self.papers.is_empty()
    }

    /// Shows the pictures of a page with reliable text that look like a scan or a screenshot. What `read` returns is
    /// laid out for the place of the picture and replaces it; `None` leaves the picture.
    /// The answer is how sure the worst of them is.
    pub(crate) fn read_pictures(
        &mut self,
        mut read: impl FnMut(&Picture, &Rect) -> Option<(Vec<crate::blocks::Block>, f32)>,
    ) -> Option<f32> {
        let mut least: Option<f32> = None;
        for Paper(n, picture) in std::mem::take(&mut self.papers) {
            if let Some(art) = self.art.get_mut(n)
                && let Some((text, sure)) = read(&picture, &art.rect).filter(|t| crate::blocks::is_text(&t.0))
            {
                (art.text, art.sure) = (text, Some(sure));
                least = Some(least.map_or(sure, |l| l.min(sure)));
            }
        }
        least
    }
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

#[repr(C)]
#[derive(Default)]
struct ImageFacts {
    width: c_uint,
    height: c_uint,
    dpi: [f32; 2],
    bits: c_uint,
    colors: c_int,
    content_id: c_int,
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
    generated = b"FPDFText_IsGenerated": fn(Handle, c_int) -> c_int;
    letter_color = b"FPDFText_GetFillColor": fn(Handle, c_int, *mut c_uint, *mut c_uint, *mut c_uint, *mut c_uint) -> c_int;
    fill_color = b"FPDFPageObj_GetFillColor": fn(Handle, *mut c_uint, *mut c_uint, *mut c_uint, *mut c_uint) -> c_int;
    stroke_color = b"FPDFPageObj_GetStrokeColor": fn(Handle, *mut c_uint, *mut c_uint, *mut c_uint, *mut c_uint) -> c_int;
    stroke_width = b"FPDFPageObj_GetStrokeWidth": fn(Handle, *mut f32) -> c_int;
    dash_count = b"FPDFPageObj_GetDashCount": fn(Handle) -> c_int;
    dash_array = b"FPDFPageObj_GetDashArray": fn(Handle, *mut f32, usize) -> c_int;
    see_through = b"FPDFPageObj_HasTransparency": fn(Handle) -> c_int;
    active = b"FPDFPageObj_SetIsActive": fn(Handle, c_int) -> c_int;
    content_id = b"FPDFPageObj_GetMarkedContentID": fn(Handle) -> c_int;
    bounds = b"FPDFPageObj_GetBounds": fn(Handle, *mut f32, *mut f32, *mut f32, *mut f32) -> c_int;
    render_part = b"FPDF_RenderPageBitmapWithMatrix": fn(Handle, Handle, *const Matrix, *const LooseBox, c_int);
    image_size = b"FPDFImageObj_GetImagePixelSize": fn(Handle, *mut c_uint, *mut c_uint) -> c_int;
    image_facts = b"FPDFImageObj_GetImageMetadata": fn(Handle, Handle, *mut ImageFacts) -> c_int;
    image_raw = b"FPDFImageObj_GetImageDataRaw": fn(Handle, *mut c_void, c_ulong) -> c_ulong;
    image_filters = b"FPDFImageObj_GetImageFilterCount": fn(Handle) -> c_int;
    image_filter = b"FPDFImageObj_GetImageFilter": fn(Handle, c_int, *mut c_void, c_ulong) -> c_ulong;
    tree = b"FPDF_StructTree_GetForPage": fn(Handle) -> Handle;
    close_tree = b"FPDF_StructTree_Close": fn(Handle);
    tree_count = b"FPDF_StructTree_CountChildren": fn(Handle) -> c_int;
    tree_child = b"FPDF_StructTree_GetChildAtIndex": fn(Handle, c_int) -> Handle;
    element_type = b"FPDF_StructElement_GetType": fn(Handle, *mut c_void, c_ulong) -> c_ulong;
    element_count = b"FPDF_StructElement_CountChildren": fn(Handle) -> c_int;
    element_child = b"FPDF_StructElement_GetChildAtIndex": fn(Handle, c_int) -> Handle;
    element_child_id = b"FPDF_StructElement_GetChildMarkedContentID": fn(Handle, c_int) -> c_int;
    element_ids = b"FPDF_StructElement_GetMarkedContentIdCount": fn(Handle) -> c_int;
    element_id = b"FPDF_StructElement_GetMarkedContentIdAtIndex": fn(Handle, c_int) -> c_int;
    attributes = b"FPDF_StructElement_GetAttributeCount": fn(Handle) -> c_int;
    attribute = b"FPDF_StructElement_GetAttributeAtIndex": fn(Handle, c_int) -> Handle;
    attribute_value = b"FPDF_StructElement_Attr_GetValue": fn(Handle, *const u8) -> Handle;
    attribute_number = b"FPDF_StructElement_Attr_GetNumberValue": fn(Handle, *mut f32) -> c_int;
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

/// One page, counted from 0, as a person sees it in the file.
pub fn draw(library: &Path, data: &[u8], n: usize) -> Option<Picture> {
    let _guard = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
    let api = Api::load(library).ok()?;
    let n = c_int::try_from(n).ok()?;
    let config = Config {
        version: 2,
        fonts: std::ptr::null(),
        isolate: std::ptr::null_mut(),
        slot: 0,
        platform: std::ptr::null_mut(),
        renderer: 0,
        font_library: 0,
    };
    // SAFETY: calls are made in the order PDFium requires; `data` outlives the document; all is closed right here.
    unsafe {
        (api.init)(&raw const config);
        let document = (api.open)(data.as_ptr().cast(), data.len(), std::ptr::null());
        let mut picture = None;
        if !document.is_null() {
            if n < (api.page_count)(document) {
                let page = (api.page)(document, n);
                if !page.is_null() {
                    picture = api.picture(page);
                    (api.close_page)(page);
                }
            }
            (api.close)(document);
        }
        (api.destroy)();
        picture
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
            let mut room = MAX_PAPERS;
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
                let (mut result, found) = self.one(page);
                if result.quality == Quality::Text {
                    self.art(page, found, &mut room, &mut result);
                } else {
                    // The page will be read from its image, with all its letters.
                    result.loose.clear();
                }
                if result.quality != Quality::Text
                    && let Some(picture) = self.picture(page)
                {
                    see(&picture, &mut result);
                }
                (self.close_page)(page);
                left = left.checked_sub(result.glyphs.len() + result.loose.len()).ok_or(PdfError::TooLarge)?;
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

    unsafe fn one(&self, page: Handle) -> (Page, Vec<Found>) {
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
            let mut left = MAX_OBJECTS;
            let mut found = Vec::new();
            for i in 0..(self.objects)(page) {
                self.shape((self.object)(page, i), &Matrix::ONE, (0, false), &mut left, &place, &mut found);
            }
            let tags = self.tags(page, &mut out.slots);
            let mut bad = 0usize;
            let text = (self.text)(page);
            if !text.is_null() {
                let mut read = self.letters(page, text, &place, &found, &tags, &mut out);
                bad = read.bad;
                (self.close_text)(text);
                let kept = keep_as_letters(&mut read.free);
                drawn_with_signs(&mut out.glyphs, &read.source, read.signs, &kept, &mut found);
                out.loose = loose_letters(read.free, &found);
                if is_hard(out.loose.iter().map(|l| l.angle)) {
                    blend(&mut found);
                }
            }
            for f in &found {
                match &f.what {
                    What::Rules { lines, fills, .. } => {
                        for (r, pen) in lines {
                            out.lines.push(*r);
                            out.pens.push(*pen);
                        }
                        // White on a white sheet is not seen.
                        out.fills.extend(fills.iter().filter(|(_, c)| c.iter().any(|v| *v < 250)));
                    }
                    What::Image { .. } => out.images.push(f.rect),
                    What::Drawing { .. } | What::Text => {}
                }
            }
            let drawn = found.iter().any(|f| matches!(f.what, What::Drawing { .. }));
            out.quality = quality(&out, bad, drawn);
            (out, found)
        }
    }

    /// Puts the letters into `out`; `Page::loose` waits until it is known what has become a drawing.
    unsafe fn letters(
        &self,
        page: Handle,
        text: Handle,
        place: &impl Fn(f32, f32) -> (f32, f32),
        found: &[Found],
        tags: &HashMap<c_int, u32>,
        out: &mut Page,
    ) -> Letters {
        // What was drawn later and hides what is under it.
        let covers: Vec<(usize, Rect, bool)> = found
            .iter()
            .enumerate()
            .filter(|(_, f)| f.solid)
            .flat_map(|(n, f)| match &f.what {
                What::Image { .. } => vec![(n, f.rect, true)],
                What::Rules { fills, .. } => fills.iter().map(|(r, _)| (n, *r, false)).collect(),
                _ => vec![],
            })
            .collect();
        let turn: HashMap<usize, usize> = found
            .iter()
            .enumerate()
            .filter(|(_, f)| matches!(f.what, What::Text))
            .map(|(n, f)| (f.object, n))
            .collect();
        let mut bad = 0;
        let mut gap = Gap::None;
        let mut turned_run = false;
        // Letters after a space of the file that seemed to have no room for it.
        let mut blanks: BTreeSet<u32> = BTreeSet::new();
        let mut source: Vec<(usize, String)> = Vec::new();
        let mut signs: HashMap<usize, Rect> = HashMap::new();
        let mut free: Vec<Free> = Vec::new();
        let mut masks: HashMap<usize, Option<Pixels>> = HashMap::new();
        // Bold made by printing twice: the same letter at almost the same place.
        let mut twins: HashMap<(char, i32, i32), usize> = HashMap::new();
        // SAFETY: letter indexes come from the counter of this open text page.
        unsafe {
            let joined = self.joined_letters(text);
            for i in 0..(self.chars)(text) {
                let code = (self.unicode)(text, i);
                let ch = char::from_u32(code).unwrap_or('\u{FFFD}');
                if ch.is_whitespace() {
                    let real = (self.generated)(text, i) != 1;
                    gap = if real || gap == Gap::Real { Gap::Real } else { Gap::Guess };
                    continue;
                }
                // PDFium marks end-of-line hyphenation with a special character.
                let ch = if code == 2 { '\u{AD}' } else { ch };
                if ch.is_control() && code != 0 {
                    continue;
                }
                let (name, font, bold, italic) = self.face(text, i);
                let sign = fonts::sign(code, &name);
                // The black arrow of Dingbats turns into a coloured picture on some computers; this one does not.
                // Word takes these two from a font with very tall lines.
                let ch = match ch {
                    '▶' => '►',
                    '\u{2217}' => '*',
                    _ => sign.unwrap_or(ch),
                };
                let mut b = LooseBox::default();
                let (mut x, mut y) = (0.0, 0.0);
                let mut m = Matrix::ONE;
                (self.loose)(text, i, &raw mut b);
                (self.origin)(text, i, &raw mut x, &raw mut y);
                if let Some(s) = joined.get(&i) {
                    (b.left, b.right, b.top, b.bottom) = (s.left, s.right, s.line[0], s.line[1]);
                    (x, y) = (f64::from(s.left), f64::from(s.y));
                }
                (self.matrix)(text, i, &raw mut m);
                let advance =
                    if joined.contains_key(&i) { b.right - b.left } else { advance(&m, &b, x as f32, y as f32) };
                let (x0, y0) = place(b.left, b.bottom);
                let (x1, y1) = place(b.right, b.top);
                // Which way the line runs on the sheet: to the right or sideways.
                let (ox, base) = place(x as f32, y as f32);
                let long = m.a.hypot(m.b).max(1e-6);
                let (ax, ay) = place(x as f32 + m.a / long * 100.0, y as f32 + m.b / long * 100.0);
                let size = (self.font_size)(text, i) as f32 * m.c.hypot(m.d);
                let size = if size > 0.5 { size } else { (y0 - y1).abs() };
                let area = Rect { left: x0.min(x1), right: x0.max(x1), top: y0.min(y1), bottom: y0.max(y1) };
                let (cx, cy) = (area.left.midpoint(area.right), base - size * 0.3);
                // Beyond the edge of the sheet nobody sees it.
                if area.right < 0.0 || area.left > out.width || base < 0.0 || base - size > out.height {
                    continue;
                }
                let object = (self.text_object)(text, i);
                let (mut r, mut g, mut bl, mut a) = (0, 0, 0, 255);
                (self.letter_color)(text, i, &raw mut r, &raw mut g, &raw mut bl, &raw mut a);
                let color = [r, g, bl].map(|v| u8::try_from(v).unwrap_or(0));
                // 3 is invisible text: this is how recognised text is placed under a scan.
                let mode = if object.is_null() { 0 } else { (self.render_mode)(object) };
                let since = turn.get(&(object as usize)).copied().unwrap_or(usize::MAX);
                let mut over = None;
                for c in covers.iter().filter(|(n, r, _)| *n > since && r.has(cx, cy)) {
                    // A stamp is a picture too, but the text is seen through it.
                    let whole = !c.2 || {
                        let mask = masks.entry(c.0).or_insert_with(|| self.alone(page, found, c.0));
                        mask.as_ref().is_none_or(|m| m.is_solid(&area))
                    };
                    if whole {
                        over = Some(c);
                        break;
                    }
                }
                let covered = over.is_some_and(|c| c.2);
                if over.is_some() && !covered {
                    // Painted over: it is not on the page a person sees.
                    gap = Gap::Real;
                    continue;
                }
                // White letters without a dark ground under them: hidden too.
                let white = color.iter().all(|v| *v > 250);
                let ground = |f: &Found| match &f.what {
                    What::Rules { fills, .. } => fills.iter().any(|(r, c)| r.has(cx, cy) && c.iter().any(|v| *v < 235)),
                    What::Drawing { .. } | What::Image { .. } => f.rect.has(cx, cy),
                    What::Text => false,
                };
                let font = match sign {
                    Some('•') => "Arial",
                    None if "←↑→↓↔↕▲►▼◄■●○".contains(ch) => "Arial",
                    Some(_) => "Segoe UI Symbol",
                    // Arrows, boxes and marks: ordinary fonts have none.
                    None if matches!(ch, '\u{2190}'..='\u{2BFF}') => "Segoe UI Symbol",
                    None => font,
                };
                let unknown = matches!(code, 0xE000..=0xF8FF | 0xFFFD | 0) || (self.unmapped)(text, i) == 1;
                let ink = color.iter().any(|v| *v > 24).then_some(color);
                let mut stand = |turned: bool, gap: Gap| {
                    let style = Style { size, bold, italic, color: ink, font, ..Style::default() };
                    let ch = if unknown && sign.is_none() { '\u{FFFD}' } else { ch };
                    let angle = (ay - base).atan2(ax - ox).to_degrees();
                    let letter = Loose {
                        ch,
                        at: [ox, base],
                        angle: if angle <= -180.0 { 180.0 } else { angle },
                        width: advance,
                        style,
                        gap: false,
                        order: i.unsigned_abs() + 1,
                    };
                    let source = (object as usize, name.clone());
                    let rank = if since == usize::MAX { free.last().map_or(0, |f| f.rank) } else { since };
                    free.push(Free { letter, source, rank, before: gap, turned });
                };
                if (ay - base).abs() > (ax - ox).abs() * 0.2 || ax < ox {
                    if mode == 3 || covered {
                        continue;
                    }
                    // A turned arrow is a drawing.
                    if matches!(ch, '\u{2190}'..='\u{2BFF}') {
                        signs.insert(object as usize, area);
                        if a > 0 && (!white || found.iter().take(since).any(ground)) {
                            stand(true, gap);
                        }
                        continue;
                    }
                    if a > 0 && (!white || found.iter().take(since).any(ground)) {
                        stand(true, gap);
                    }
                    let up = ay < base;
                    let next = out.aside.last().is_some_and(|l| {
                        l.up == up
                            && (l.rect.left - area.left).abs() < size
                            && (l.rect.top - area.bottom).abs().min((area.top - l.rect.bottom).abs()) < size * 1.5
                    });
                    if !turned_run || !next {
                        out.aside.push(Aside { text: String::new(), rect: area, size, up, stretch: 0.0 });
                    }
                    turned_run = true;
                    if let Some(last) = out.aside.last_mut() {
                        if gap != Gap::None && !last.text.is_empty() {
                            last.text.push(' ');
                        }
                        last.text.push(ch);
                        last.rect = last.rect.union(&area);
                    }
                    gap = Gap::None;
                    continue;
                }
                turned_run = false;
                let hidden = mode == 3 || a == 0 || covered;
                if !hidden && sign.is_none() {
                    bad += usize::from(unknown);
                }
                if code == 0 {
                    continue;
                }
                if white && !hidden && !found.iter().take(since).any(ground) {
                    gap = Gap::Real;
                    continue;
                }
                let key = |dx: i32, dy: i32| (ch, (area.left / 2.0) as i32 + dx, (base / 2.0) as i32 + dy);
                let twin = (-1..=1).flat_map(|dx| (-1..=1).map(move |dy| (dx, dy))).find_map(|(dx, dy)| {
                    let n = *twins.get(&key(dx, dy))?;
                    let o = out.glyphs.get(n)?;
                    let close = (o.left - area.left).abs() < 0.12 * size && (o.base - base).abs() < 0.12 * size;
                    (close && !hidden && (o.size - size).abs() < 0.5).then_some(n)
                });
                if let Some(n) = twin {
                    out.glyphs[n].bold |= (out.glyphs[n].left - area.left).abs() > 0.05;
                    continue;
                }
                if !hidden {
                    stand(false, gap);
                }
                let list = if hidden { &mut out.hidden } else { &mut out.glyphs };
                // Letters of one font come in a row in the file and the dots between them separately, so a space
                // is trusted only if there really is room between these letters on the sheet: «St. Louis».
                let space = list.last().is_some_and(|p| {
                    let room = area.left - p.right;
                    let wanted = match gap {
                        Gap::Real => 0.05,
                        Gap::Guess => 0.12,
                        Gap::None => 0.4,
                    };
                    (p.base - base).abs() < 0.5 * size && room > wanted * size
                });
                if gap == Gap::Real && !space && !hidden {
                    blanks.insert(i.unsigned_abs() + 1);
                }
                gap = Gap::None;
                let tag = if object.is_null() { 0 } else { (self.content_id)(object) };
                let glyph = Glyph {
                    ch,
                    left: area.left,
                    right: area.right,
                    base,
                    size,
                    bold,
                    italic,
                    font,
                    gap: space,
                    color: ink,
                    tag: tags.get(&tag).copied().unwrap_or(0),
                    order: i.unsigned_abs() + 1,
                    ..Glyph::default()
                };
                if !hidden {
                    twins.insert(key(0, 0), list.len());
                }
                let parts = parts(&glyph.ch);
                if !hidden {
                    source.extend(parts.iter().map(|_| (object as usize, name.clone())));
                }
                let step = (glyph.right - glyph.left) / parts.len() as f32;
                for (n, &ch) in parts.iter().enumerate() {
                    let left = glyph.left + step * n as f32;
                    let right = if n + 1 == parts.len() { glyph.right } else { left + step };
                    list.push(Glyph { ch, left, right, gap: glyph.gap && n == 0, ..glyph.clone() });
                }
            }
        }
        spread_words(&mut out.glyphs);
        shape_letters(&mut out.glyphs, &source);
        part_words(&mut out.glyphs, &blanks);
        out.turned = out.aside.iter().map(|a| a.text.clone()).collect();
        Letters { bad, source, signs, free }
    }

    /// Letters printed with one sign, as «ffi» or «tt», where they belong. PDFium gives all of them the place of the sign
    /// or, for some fonts, a place far beyond the page.
    unsafe fn joined_letters(&self, text: Handle) -> HashMap<c_int, Seat> {
        struct Sign {
            from: c_int,
            to: c_int,
            object: usize,
            x: f32,
            y: f32,
            left: f32,
            right: f32,
            size: f32,
            line: [f32; 2],
        }
        let mut signs: Vec<Sign> = Vec::new();
        // SAFETY: letter indexes come from the counter of this open text page.
        unsafe {
            for i in 0..(self.chars)(text) {
                let (mut x, mut y) = (0.0, 0.0);
                let mut m = Matrix::ONE;
                (self.matrix)(text, i, &raw mut m);
                let blank = char::from_u32((self.unicode)(text, i)).is_none_or(char::is_whitespace);
                if (self.generated)(text, i) == 1 || blank || m.b.abs() > 0.01 || m.a <= 0.0 {
                    continue;
                }
                let mut b = LooseBox::default();
                (self.loose)(text, i, &raw mut b);
                (self.origin)(text, i, &raw mut x, &raw mut y);
                let (x, y, object) = (x as f32, y as f32, (self.text_object)(text, i) as usize);
                if let Some(s) = signs.last_mut()
                    && s.object == object
                    && s.to == i
                    && (s.x - x).abs() < 0.01
                    && (s.y - y).abs() < 0.01
                {
                    (s.to, s.right) = (i + 1, s.right.max(b.right));
                    continue;
                }
                let size = (self.font_size)(text, i) as f32 * m.a;
                signs.push(Sign {
                    from: i,
                    to: i + 1,
                    object,
                    x,
                    y,
                    left: b.left,
                    right: b.right,
                    size,
                    line: [b.top, b.bottom],
                });
            }
        }
        let mut out = HashMap::new();
        for n in 0..signs.len() {
            let s = &signs[n];
            let count = s.to - s.from;
            let before = n.checked_sub(1).and_then(|i| signs.get(i));
            let after = signs.get(n + 1);
            let guess = 0.3 * s.size * count as f32;
            let limit = 8.0 * s.size.max(1.0);
            let far = |o: &Sign| (o.x - s.x).abs() > limit || (o.y - s.y).abs() > limit;
            // Letters of the same word: no space between them.
            let before = before.filter(|o| far(o) && (count > 1 || o.to == s.from));
            let after = after.filter(|o| far(o) && (count > 1 || o.from == s.to));
            let place = match (before, after) {
                (Some(a), Some(b)) if (a.y - b.y).abs() < 0.5 && b.left > a.right && b.left - a.right < limit => {
                    Some((a, a.right, b.left))
                }
                _ if count < 2 => None,
                (Some(a), _) if a.to == s.from => Some((a, a.right, a.right + guess)),
                (_, Some(b)) if b.from == s.to => Some((b, b.left - guess, b.left)),
                // A word of its own at the end of a line.
                (Some(a), Some(_)) => Some((a, a.right + 0.25 * s.size, a.right + 0.25 * s.size + guess)),
                _ => Some((s, s.left, s.right)),
            };
            let Some((like, left, right)) = place else { continue };
            let step = (right - left) / count as f32;
            for i in 0..count {
                let at = left + step * i as f32;
                out.insert(s.from + i, Seat { left: at, right: at + step, y: like.y, line: like.line });
            }
        }
        out
    }

    /// The name in the file, the font for Word, bold and italic.
    unsafe fn face(&self, text: Handle, i: c_int) -> (String, &'static str, bool, bool) {
        let mut name = [0u8; 128];
        let mut flags = 0;
        // SAFETY: the buffer length is passed along with it; PDFium writes nothing beyond it.
        let (len, weight) = unsafe {
            let n = (self.font)(text, i, name.as_mut_ptr().cast(), name.len() as c_ulong, &raw mut flags);
            (n as usize, (self.weight)(text, i))
        };
        let name = if len <= name.len() { &name[..len] } else { &[] };
        let name = String::from_utf8_lossy(name).trim_end_matches('\0').to_string();
        let small = name.to_lowercase();
        let has = |list: &[&str]| list.iter().any(|n| small.contains(n));
        let bold = weight >= 600 || has(&["bold", "black", "heavy", "cmbx"]);
        let italic = has(&["italic", "oblique", "cmti"]) || flags & 64 != 0;
        let font = fonts::from_file(&name, flags);
        (name, font, bold, italic)
    }

    /// Which paragraph of the file's own outline each piece of the page belongs to.
    unsafe fn tags(&self, page: Handle, slots: &mut Vec<Option<Slot>>) -> HashMap<c_int, u32> {
        let mut out = HashMap::new();
        // SAFETY: the tree is closed right here; its elements are not kept.
        unsafe {
            let tree = (self.tree)(page);
            if tree.is_null() {
                return out;
            }
            let mut walk = Walk { tables: 0, left: MAX_OBJECTS, slots, ids: &mut out };
            for i in 0..(self.tree_count)(tree) {
                self.element((self.tree_child)(tree, i), 0, 0, None, &mut Rows::default(), &mut walk);
            }
            (self.close_tree)(tree);
        }
        out
    }

    unsafe fn element(
        &self,
        element: Handle,
        depth: usize,
        tag: u32,
        slot: Option<Slot>,
        rows: &mut Rows,
        walk: &mut Walk,
    ) {
        if element.is_null() || depth > 60 || walk.left == 0 {
            return;
        }
        walk.left -= 1;
        // SAFETY: `element` belongs to an open tree; the buffer length is passed along with it.
        unsafe {
            let mut name = [0u8; 48];
            let len = (self.element_type)(element, name.as_mut_ptr().cast(), name.len() as c_ulong) as usize;
            let name: String =
                name[..len.min(name.len())].chunks(2).map(|c| char::from(c[0])).take_while(|c| *c != '\0').collect();
            let (mut tag, mut slot) = (tag, slot);
            let mut own = Rows::default();
            let mut rows = rows;
            match name.as_str() {
                "Table" => {
                    walk.tables += 1;
                    own.table = walk.tables;
                    rows = &mut own;
                }
                "TR" => {
                    rows.row += 1;
                    rows.col = 0;
                }
                "TD" | "TH" if rows.table > 0 && rows.row > 0 => {
                    let span = |key: &[u8]| {
                        (0..(self.attributes)(element))
                            .find_map(|i| {
                                let value = (self.attribute_value)((self.attribute)(element, i), key.as_ptr());
                                let mut n = 0.0;
                                (!value.is_null() && (self.attribute_number)(value, &raw mut n) == 1).then_some(n)
                            })
                            .map_or(1, |n| (n as u32).clamp(1, 200))
                    };
                    let (cols, high) = (span(b"ColSpan\0"), span(b"RowSpan\0"));
                    let row = rows.row - 1;
                    while rows.taken.contains(&(row, rows.col)) {
                        rows.col += 1;
                    }
                    for r in row..row + high {
                        for c in rows.col..rows.col + cols {
                            rows.taken.insert((r, c));
                        }
                    }
                    slot = Some(Slot { table: rows.table, row, col: rows.col, rows: high, cols });
                    rows.col += cols;
                }
                _ => {}
            }
            let paragraph = matches!(
                name.as_str(),
                "P" | "H" | "H1" | "H2" | "H3" | "H4" | "H5" | "H6" | "Title" | "Caption" | "Note" | "LI" | "TOCI"
            ) || matches!(name.as_str(), "Div" | "TD" | "TH" | "BlockQuote" | "Form");
            if paragraph {
                walk.slots.push(slot);
                tag = u32::try_from(walk.slots.len()).unwrap_or(0);
            }
            let mut add = |id: c_int| {
                if id >= 0 && tag > 0 {
                    walk.ids.entry(id).or_insert(tag);
                }
            };
            for i in 0..(self.element_ids)(element) {
                add((self.element_id)(element, i));
            }
            let count = (self.element_count)(element);
            for i in 0..count {
                add((self.element_child_id)(element, i));
            }
            for i in 0..count {
                self.element((self.element_child)(element, i), depth + 1, tag, slot, rows, walk);
            }
        }
    }

    unsafe fn shape(
        &self,
        object: Handle,
        outer: &Matrix,
        (depth, see_through): (usize, bool),
        left: &mut usize,
        place: &impl Fn(f32, f32) -> (f32, f32),
        out: &mut Vec<Found>,
    ) {
        if object.is_null() || depth > 8 || *left == 0 {
            return;
        }
        *left -= 1;
        let mut add = |rect, solid, what| out.push(Found { object: object as usize, rect, solid, what });
        const NOWHERE: Rect = Rect { left: 0.0, top: 0.0, right: 0.0, bottom: 0.0 };
        let around = |points: &[(f32, f32)]| {
            let side =
                |f: fn(f32, f32) -> f32, from: f32, get: fn(&(f32, f32)) -> f32| points.iter().map(get).fold(from, f);
            Rect {
                left: side(f32::min, f32::MAX, |p| p.0),
                right: side(f32::max, f32::MIN, |p| p.0),
                top: side(f32::min, f32::MAX, |p| p.1),
                bottom: side(f32::max, f32::MIN, |p| p.1),
            }
        };
        // SAFETY: `object` belongs to an open page; part indexes come from its own counters.
        unsafe {
            let mut own = Matrix::ONE;
            (self.object_matrix)(object, &raw mut own);
            let m = own.then(outer);
            let at = |x: f32, y: f32| {
                let (x, y) = m.apply(x, y);
                place(x, y)
            };
            let see_through = see_through || (self.see_through)(object) == 1;
            let color =
                |get: unsafe extern "C" fn(Handle, *mut c_uint, *mut c_uint, *mut c_uint, *mut c_uint) -> c_int| {
                    let (mut r, mut g, mut b, mut a) = (0, 0, 0, 255);
                    get(object, &raw mut r, &raw mut g, &raw mut b, &raw mut a);
                    ([r, g, b].map(|v| u8::try_from(v).unwrap_or(0)), a)
                };
            match (self.kind)(object) {
                1 => add(NOWHERE, false, What::Text),
                2 => {
                    let (mut fill, mut stroke) = (0, 0);
                    (self.draw_mode)(object, &raw mut fill, &raw mut stroke);
                    let (ground, ground_seen) = color(self.fill_color);
                    let (ink, ink_seen) = color(self.stroke_color);
                    let (fill, stroke) = (fill != 0 && ground_seen > 12, stroke != 0 && ink_seen > 12);
                    if !fill && !stroke {
                        return;
                    }
                    let mut thick = 0.0;
                    (self.stroke_width)(object, &raw mut thick);
                    let scale = (m.a * m.d - m.b * m.c).abs().sqrt();
                    let thick = (thick * scale).max(0.1);
                    let mut dash = [0.0f32; 8];
                    let count = usize::try_from((self.dash_count)(object)).unwrap_or(0);
                    if !(1..=dash.len()).contains(&count) || (self.dash_array)(object, dash.as_mut_ptr(), count) == 0 {
                        dash = [0.0; 8];
                    }
                    // One number stands for both.
                    let dash = [dash[0] * scale, if count == 1 { dash[0] } else { dash[1] } * scale];
                    // Separate figures of one path.
                    let mut figures: Vec<Vec<(f32, f32)>> = Vec::new();
                    let mut straight = true;
                    for i in 0..(self.segments)(object) {
                        let s = (self.segment)(object, i);
                        let (mut x, mut y) = (0.0, 0.0);
                        if s.is_null() || (self.point)(s, &raw mut x, &raw mut y) == 0 {
                            continue;
                        }
                        let p = at(x, y);
                        let kind = (self.segment_kind)(s);
                        straight &= kind != 1;
                        match figures.last_mut() {
                            Some(f) if kind != 2 => f.push(p),
                            _ => figures.push(vec![p]),
                        }
                        if (self.closes)(s) == 1
                            && let Some(f) = figures.last_mut()
                        {
                            f.push(f[0]);
                        }
                    }
                    figures.retain(|f| f.len() > 1);
                    let Some(whole) = figures.iter().map(|f| around(f)).reduce(|a, b| a.union(&b)) else { return };
                    let level = |w: &[(f32, f32)]| (w[0].0 - w[1].0).abs() < 0.7 || (w[0].1 - w[1].1).abs() < 0.7;
                    straight &= figures.iter().all(|f| f.windows(2).all(level));
                    if !straight {
                        let grown = Rect {
                            left: whole.left - thick / 2.0 - 1.0,
                            top: whole.top - thick / 2.0 - 1.0,
                            right: whole.right + thick / 2.0 + 1.0,
                            bottom: whole.bottom + thick / 2.0 + 1.0,
                        };
                        let pale = ground.iter().all(|v| *v > 250);
                        add(grown, false, What::Drawing { hollow: !fill || pale, white: fill && pale });
                        return;
                    }
                    let (mut lines, mut fills) = (Vec::new(), Vec::new());
                    for f in &figures {
                        let r = around(f);
                        if stroke {
                            for w in f.windows(2) {
                                let l = around(w);
                                let pen = Pen { width: thick, color: ink, dash };
                                if l.width() > 4.0 {
                                    lines.push((Rect { bottom: l.top, ..l }, pen));
                                } else if l.height() > 4.0 {
                                    lines.push((Rect { right: l.left, ..l }, pen));
                                }
                            }
                        }
                        if !fill {
                            continue;
                        }
                        // A thin fill is a drawn line. White ones only separate coloured cells.
                        let pen = |width: f32| Pen { width: width.max(0.1), color: ground, dash: [0.0; 2] };
                        let (x, y) = (r.left.midpoint(r.right), r.top.midpoint(r.bottom));
                        if r.height() <= 3.0 && r.width() > 4.0 {
                            if ground.iter().any(|v| *v < 250) {
                                lines.push((Rect { top: y, bottom: y, ..r }, pen(r.height())));
                            }
                        } else if r.width() <= 3.0 && r.height() > 4.0 {
                            if ground.iter().any(|v| *v < 250) {
                                lines.push((Rect { left: x, right: x, ..r }, pen(r.width())));
                            }
                        } else if f.len() <= 6 {
                            fills.push((r, ground));
                        } else {
                            // A figure with corners inside: its outline as it is.
                            add(whole, false, What::Drawing { hollow: false, white: false });
                            return;
                        }
                    }
                    add(whole, !see_through && ground_seen == 255, What::Rules { lines, fills, seen: ground_seen });
                }
                // A picture takes up the unit square of its matrix.
                3 => {
                    let corners = [at(0.0, 0.0), at(1.0, 0.0), at(0.0, 1.0), at(1.0, 1.0)];
                    let rect = around(&corners);
                    let (mut w, mut h) = (0, 0);
                    (self.image_size)(object, &raw mut w, &raw mut h);
                    let upright = (corners[2].0 - rect.left).abs() < 0.1
                        && (corners[2].1 - rect.top).abs() < 0.1
                        && (corners[1].0 - rect.right).abs() < 0.1
                        && (corners[1].1 - rect.bottom).abs() < 0.1;
                    if rect.width() > 0.2 && rect.height() > 0.2 {
                        add(rect, !see_through, What::Image { wide: w, high: h, upright });
                    }
                }
                // A gradient.
                4 => {
                    let mut b = LooseBox::default();
                    (self.bounds)(object, &raw mut b.left, &raw mut b.bottom, &raw mut b.right, &raw mut b.top);
                    let at = |x, y| {
                        let (x, y) = outer.apply(x, y);
                        place(x, y)
                    };
                    let rect = around(&[at(b.left, b.bottom), at(b.right, b.top)]);
                    add(rect, false, What::Drawing { hollow: false, white: false });
                }
                5 => {
                    for i in 0..(self.form_objects)(object) {
                        let part = (self.form_object)(object, c_ulong::from(i.unsigned_abs()));
                        self.shape(part, &m, (depth + 1, see_through), left, place, out);
                    }
                }
                _ => {}
            }
        }
    }

    /// Cuts pictures and drawings out of the page.
    unsafe fn art(&self, page: Handle, found: Vec<Found>, room: &mut usize, out: &mut Page) {
        out.images.clear();
        let sheet = Rect { left: 0.0, top: 0.0, right: out.width, bottom: out.height };
        let text = is_text_over(out);
        let groups = gather(&found, &sheet, &text);
        // SAFETY: the objects belong to the open page; the page is closed without saving after this.
        unsafe {
            for f in &found {
                (self.active)(f.object as Handle, 0);
            }
            for group in groups {
                let parts: Vec<&Found> = group.parts.iter().map(|n| &found[*n]).collect();
                for f in &parts {
                    (self.active)(f.object as Handle, 1);
                }
                let mut k = 0.0f32;
                for f in &parts {
                    if let What::Image { wide, high, .. } = f.what {
                        k = k.max(wide as f32 / f.rect.width()).max(high as f32 / f.rect.height());
                    }
                }
                let drawn = parts.iter().any(|f| !matches!(f.what, What::Image { .. }));
                k = k.clamp(if drawn || k == 0.0 { 300.0 / 72.0 } else { 100.0 / 72.0 }, 600.0 / 72.0);
                let photo = match parts.as_slice() {
                    [Found { object, solid: true, rect, what: What::Image { upright: true, .. } }]
                        if sheet.holds(rect, 0.5) =>
                    {
                        self.photo(page, *object as Handle, rect)
                    }
                    _ => None,
                };
                let art = photo.or_else(|| self.cut(page, &group.rect, k));
                if let Some(a) = &art
                    && parts.iter().all(|f| matches!(f.what, What::Image { .. }))
                    && a.rect.width() > 140.0
                    && a.rect.height() > 40.0
                    && *room > 0
                    // A picture under the text of the page is its background.
                    && !out.glyphs.iter().any(|g| a.rect.has(g.left.midpoint(g.right), g.base - 0.3 * g.size))
                    && let Some(paper) = self.pixels(page, &a.rect, k.min(300.0 / 72.0)).and_then(Pixels::paper)
                {
                    *room = room.saturating_sub(paper.data.len());
                    out.papers.push(Paper(out.art.len(), paper));
                }
                for f in &parts {
                    (self.active)(f.object as Handle, 0);
                }
                out.art.extend(art);
                // What has gone into the picture is not a border or a background any more.
                for f in &parts {
                    if let What::Rules { lines, fills, .. } = &f.what {
                        for (l, _) in lines {
                            if let Some(n) = out.lines.iter().position(|o| o == l) {
                                out.lines.remove(n);
                                out.pens.remove(n);
                            }
                        }
                        out.fills.retain(|o| !fills.contains(o));
                    }
                }
            }
        }
    }

    /// The photograph as it lies in the file: packing it anew would make the document many times larger.
    unsafe fn photo(&self, page: Handle, object: Handle, rect: &Rect) -> Option<Art> {
        // SAFETY: buffer lengths are passed along with the buffers.
        unsafe {
            let mut facts = ImageFacts::default();
            let mut name = [0u8; 16];
            let len = (self.image_filter)(object, 0, name.as_mut_ptr().cast(), name.len() as c_ulong) as usize;
            if (self.image_filters)(object) != 1
                || !name[..len.min(name.len())].starts_with(b"DCTDecode")
                || (self.image_facts)(object, page, &raw mut facts) == 0
                || !matches!(facts.bits, 8 | 24)
            {
                return None;
            }
            // A picture cut by a frame of another shape shows the paper at the edges.
            let small = self.pixels(page, rect, 1.0)?;
            let inner = small.data.chunks_exact(small.width * 4).skip(1);
            let whole = inner.take(small.height.saturating_sub(2)).all(|row| {
                row.as_chunks::<4>().0.iter().skip(1).take(small.width.saturating_sub(2)).all(|p| p[3] == 255)
            });
            if !whole {
                return None;
            }
            let size = (self.image_raw)(object, std::ptr::null_mut(), 0);
            if size == 0 || size as usize > MAX_PHOTO {
                return None;
            }
            let mut bytes = vec![0u8; size as usize];
            (self.image_raw)(object, bytes.as_mut_ptr().cast(), size);
            bytes.starts_with(&[0xFF, 0xD8, 0xFF]).then_some(Art {
                rect: *rect,
                bytes,
                format: Format::Jpeg,
                text: Vec::new(),
                sure: None,
            })
        }
    }

    unsafe fn cut(&self, page: Handle, rect: &Rect, k: f32) -> Option<Art> {
        // SAFETY: the page is open.
        let mut p = unsafe { self.pixels(page, rect, k) }?;
        // Empty edges go: a picture may be cut by a frame and be smaller than its own rectangle.
        let seen = |x: usize, y: usize, p: &Pixels| p.data[(y * p.width + x) * 4 + 3] > 0;
        let rows: Vec<usize> = (0..p.height).filter(|&y| (0..p.width).any(|x| seen(x, y, &p))).collect();
        let cols: Vec<usize> = (0..p.width).filter(|&x| rows.iter().any(|&y| seen(x, y, &p))).collect();
        let (top, bottom) = (*rows.first()?, *rows.last()? + 1);
        let (left, right) = (*cols.first()?, *cols.last()? + 1);
        let data: Vec<u8> = p
            .data
            .chunks_exact(p.width * 4)
            .skip(top)
            .take(bottom - top)
            .flat_map(|row| row[left * 4..right * 4].iter().copied())
            .collect();
        (p.width, p.height, p.data) = (right - left, bottom - top, data);
        let at = |v: usize, from: f32| from + v as f32 / p.scale;
        let place =
            Rect { left: at(left, p.left), right: at(right, p.left), top: at(top, p.top), bottom: at(bottom, p.top) };
        // White on white paper is nothing.
        if p.data.as_chunks::<4>().0.iter().all(|c| c[3] < 8 || c[..3].iter().all(|v| *v > 250)) {
            return None;
        }
        let bytes = crate::blocks::png(p.width, p.height, &p.data)?;
        Some(Art { rect: place, bytes, format: Format::Png, text: Vec::new(), sure: None })
    }

    /// One object of the page without the others.
    unsafe fn alone(&self, page: Handle, found: &[Found], n: usize) -> Option<Pixels> {
        // SAFETY: the objects belong to the open page and are all switched on again.
        unsafe {
            for (i, f) in found.iter().enumerate() {
                (self.active)(f.object as Handle, c_int::from(i == n));
            }
            let out = self.pixels(page, &found[n].rect, 1.0);
            for f in found {
                (self.active)(f.object as Handle, 1);
            }
            out
        }
    }

    /// Draws a part of the page; what is empty stays transparent.
    unsafe fn pixels(&self, page: Handle, rect: &Rect, k: f32) -> Option<Pixels> {
        let k = k.min((MAX_PIXELS / (rect.width() * rect.height()).max(1.0)).sqrt());
        let (w, h) = ((rect.width() * k).round().max(1.0), (rect.height() * k).round().max(1.0));
        let (left, top) = (rect.left, rect.top);
        // SAFETY: buffer sizes come from PDFium itself; the bitmap is closed before returning.
        unsafe {
            let bitmap = (self.bitmap)(w as c_int, h as c_int, 1);
            if bitmap.is_null() {
                return None;
            }
            (self.fill)(bitmap, 0, 0, w as c_int, h as c_int, 0);
            let m = Matrix { a: k, b: 0.0, c: 0.0, d: k, e: -left * k, f: -top * k };
            let all = LooseBox { left: 0.0, top: 0.0, right: w, bottom: h };
            // 0x10: red goes first.
            (self.render_part)(bitmap, page, &raw const m, &raw const all, 0x10);
            let (start, stride) = ((self.buffer)(bitmap).cast::<u8>(), (self.stride)(bitmap));
            let (width, height, stride) = (w as usize, h as usize, stride.unsigned_abs() as usize);
            let data = (!start.is_null() && stride >= width * 4).then(|| {
                let all = std::slice::from_raw_parts(start, stride * height);
                all.chunks_exact(stride).flat_map(|row| row[..width * 4].iter().copied()).collect()
            });
            (self.close_bitmap)(bitmap);
            Some(Pixels { width, height, data: data?, left, top, scale: k })
        }
    }
}

const MAX_PHOTO: usize = 64 << 20;
/// Bytes of pictures with text kept in memory until they are read.
const MAX_PAPERS: usize = 200 << 20;
const MAX_PIXELS: f32 = 9e6;

struct Pixels {
    width: usize,
    height: usize,
    data: Vec<u8>,
    left: f32,
    top: f32,
    scale: f32,
}

impl Pixels {
    /// The picture on white paper, if it looks like a page or a screenshot: an even light ground and dark strokes on it.
    fn paper(self) -> Option<Picture> {
        let mut data = Vec::with_capacity(self.width * self.height * 3);
        let mut shades = [0usize; 32];
        for p in self.data.as_chunks::<4>().0 {
            let a = u32::from(p[3]);
            // The colours of a transparent bitmap may be given with the opacity already counted in; opaque ones are as
            // they are.
            let on = |v: u8| ((u32::from(v) * a + 255 * (255 - a)) / 255).min(255) as u8;
            let [r, g, b] = [on(p[0]), on(p[1]), on(p[2])];
            let grey = (u32::from(b) * 29 + u32::from(g) * 150 + u32::from(r) * 77) >> 8;
            shades[(grey / 8) as usize] += 1;
            data.extend([b, g, r]);
        }
        let all = (self.width * self.height).max(1);
        let near = |n: usize| shades[n.saturating_sub(1)..(n + 2).min(32)].iter().sum::<usize>();
        let ground = (16..32).max_by_key(|n| near(*n))?;
        let dark: usize = shades[..ground.saturating_sub(7)].iter().sum();
        let page = near(ground) * 20 > all * 9 && (all / 200..all * 2 / 5).contains(&dark);
        page.then_some(Picture { width: self.width, height: self.height, data })
    }

    /// Nothing is seen through this place.
    fn is_solid(&self, r: &Rect) -> bool {
        let at = |v: f32, from: f32, end: usize| (((v - from) * self.scale) as usize).min(end.saturating_sub(1));
        let (x0, x1) = (at(r.left, self.left, self.width), at(r.right, self.left, self.width));
        let (y0, y1) = (at(r.top, self.top, self.height), at(r.bottom, self.top, self.height));
        let all = (x1 - x0 + 1) * (y1 - y0 + 1);
        let seen = |(x, y): (usize, usize)| self.data.get((y * self.width + x) * 4 + 3).is_some_and(|a| *a > 240);
        let solid = (y0..=y1).flat_map(|y| (x0..=x1).map(move |x| (x, y))).filter(|p| seen(*p)).count();
        solid * 10 > all * 9
    }
}

/// The place of one letter of a joined sign.
struct Seat {
    left: f32,
    right: f32,
    y: f32,
    line: [f32; 2],
}

/// What stood before a letter in the file.
#[derive(Clone, Copy, PartialEq)]
enum Gap {
    None,
    /// PDFium put a space there by the distance.
    Guess,
    Real,
}

/// Rows and columns of a table while its outline is read.
#[derive(Default)]
struct Rows {
    table: u32,
    row: u32,
    col: u32,
    taken: BTreeSet<(u32, u32)>,
}

struct Walk<'a> {
    tables: u32,
    left: usize,
    slots: &'a mut Vec<Option<Slot>>,
    ids: &'a mut HashMap<c_int, u32>,
}

/// An object of the page in the order of drawing.
struct Found {
    object: usize,
    rect: Rect,
    /// Nothing is seen through it.
    solid: bool,
    what: What,
}

enum What {
    Text,
    /// Horizontal and vertical lines and rectangles.
    Rules {
        lines: Vec<(Rect, Pen)>,
        fills: Vec<(Rect, Color)>,
        /// How much of the paper a fill covers: 255 for all of it.
        seen: c_uint,
    },
    /// Anything with curves and slanted lines. A hollow one is a frame: other things may stand inside it.
    Drawing {
        hollow: bool,
        /// Filled with the colour of the paper.
        white: bool,
    },
    Image {
        wide: c_uint,
        high: c_uint,
        upright: bool,
    },
}

/// Things drawn together: they become one picture.
struct Group {
    rect: Rect,
    parts: Vec<usize>,
}

/// A letter turned by less, in degrees, stands upright for a reader.
pub(crate) const UPRIGHT: f32 = 1.5;

/// Do so many letters stand off the upright that the page may go to `regions`?
pub(crate) fn is_hard(angles: impl Iterator<Item = f32>) -> bool {
    const LEAST: usize = 20;
    angles.filter(|a| a.abs() > UPRIGHT).count() >= LEAST
}

/// Grounds that let the paper through get the colour that is seen. Only on hard pages, as `is_text_over`.
fn blend(found: &mut [Found]) {
    for f in found {
        if let What::Rules { fills, seen, .. } = &mut f.what {
            let share = (*seen).min(255) as f32 / 255.0;
            for v in fills.iter_mut().flat_map(|f| &mut f.1) {
                *v = (255.0 - share * (255.0 - f32::from(*v))).round() as u8;
            }
        }
    }
}

/// Is a drawing at this place only the ground of a page: a watermark, a border? Then the lines of tables over it are
/// not a part of it. Asked only on pages that go to `regions`: all others stay as they are.
fn is_text_over(page: &Page) -> impl Fn(&Rect) -> bool + use<> {
    let hard = is_hard(page.loose.iter().map(|l| l.angle));
    let sheet = page.width * page.height;
    let middle = |g: &Glyph| (g.left.midpoint(g.right), g.base - 0.3 * g.size);
    let letters: Vec<(f32, f32)> = if hard { page.glyphs.iter().map(middle).collect() } else { Vec::new() };
    move |r| r.width() * r.height() > 0.1 * sheet && letters.iter().filter(|(x, y)| r.has(*x, *y)).count() > 300
}

fn gather(found: &[Found], sheet: &Rect, ground: &dyn Fn(&Rect) -> bool) -> Vec<Group> {
    let area = |r: &Rect| r.width().max(0.0) * r.height().max(0.0);
    let clip = |r: &Rect| Rect {
        left: r.left.max(sheet.left),
        top: r.top.max(sheet.top),
        right: r.right.min(sheet.right),
        bottom: r.bottom.min(sheet.bottom),
    };
    let mut alone: Vec<Group> = Vec::new();
    let mut small: Vec<usize> = Vec::new();
    for (n, f) in found.iter().enumerate() {
        let r = clip(&f.rect);
        if !matches!(f.what, What::Drawing { .. } | What::Image { .. }) || r.width() <= 0.0 || r.height() <= 0.0 {
            continue;
        }
        // A frame or a background: what lies inside does not belong to it.
        let frame = matches!(f.what, What::Drawing { hollow: true, .. }) && r.width() > 60.0 && r.height() > 20.0;
        if frame || area(&r) > area(sheet) * 0.4 {
            alone.push(Group { rect: r, parts: vec![n] });
        } else {
            small.push(n);
        }
    }
    // Neighbours are found on a sheet of squares: a map may consist of thousands of pieces.
    const SQUARE: f32 = 3.0;
    let (wide, high) = ((sheet.right / SQUARE) as usize + 2, (sheet.bottom / SQUARE) as usize + 2);
    let mut squares = vec![0usize; wide * high];
    let mut names: Vec<usize> = (0..=small.len()).collect();
    fn root(names: &mut [usize], mut n: usize) -> usize {
        while names[n] != n {
            names[n] = names[names[n]];
            n = names[n];
        }
        n
    }
    for (i, &n) in small.iter().enumerate() {
        let r = clip(&found[n].rect);
        for y in (r.top / SQUARE) as usize..=(r.bottom / SQUARE) as usize {
            for x in (r.left / SQUARE) as usize..=(r.right / SQUARE) as usize {
                let old = std::mem::replace(&mut squares[y.min(high - 1) * wide + x.min(wide - 1)], i + 1);
                if old > 0 {
                    let (a, b) = (root(&mut names, old), root(&mut names, i + 1));
                    names[a] = b;
                }
            }
        }
    }
    let mut groups: BTreeMap<usize, Group> = BTreeMap::new();
    for (i, &n) in small.iter().enumerate() {
        let r = clip(&found[n].rect);
        let g = groups.entry(root(&mut names, i + 1)).or_insert(Group { rect: r, parts: Vec::new() });
        g.rect = g.rect.union(&r);
        g.parts.push(n);
    }
    let mut out: Vec<Group> = groups.into_values().collect();
    if out.len() > 150 {
        // A drawing scattered over the page: one picture instead of hundreds of crumbs.
        let one = out.into_iter().reduce(|mut a, b| {
            a.rect = a.rect.union(&b.rect);
            a.parts.extend(b.parts);
            a
        });
        out = one.into_iter().collect();
    }
    // A white figure in the middle of a drawing hides what was drawn before it and lies under the rest.
    alone.retain(|a| {
        let n = a.parts[0];
        if !matches!(found[n].what, What::Drawing { white: true, .. }) {
            return true;
        }
        let near = |p: &usize| meet(&found[*p].rect, &a.rect);
        let around = |g: &&mut Group| {
            g.rect.holds(&a.rect, 1.0)
                && g.parts.iter().any(|p| *p < n && near(p))
                && g.parts.iter().any(|p| *p > n && near(p))
        };
        let Some(g) = out.iter_mut().find(around) else { return true };
        g.parts.push(n);
        g.parts.sort_unstable();
        false
    });
    // Straight lines and rectangles inside a drawing are a part of it.
    let mut taken = BTreeSet::new();
    for g in out.iter_mut().filter(|g| !ground(&g.rect)) {
        for (n, f) in found.iter().enumerate() {
            let inside = matches!(f.what, What::Rules { .. }) && g.rect.holds(&f.rect, 1.0);
            if inside && taken.insert(n) {
                g.parts.push(n);
            }
        }
        g.parts.sort_unstable();
    }
    alone.extend(out);
    // In the order of drawing: the later one lies over the earlier.
    alone.sort_by_key(|g| g.parts[0]);
    alone
}

/// Do two rectangles have a part in common?
fn meet(a: &Rect, b: &Rect) -> bool {
    a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom
}

/// What is known about the letters of a page besides `Page::glyphs`.
struct Letters {
    /// How many of them cannot be trusted.
    bad: usize,
    /// The object and the font of each one in `glyphs`.
    source: Vec<(usize, String)>,
    /// Turned arrows: they are drawings.
    signs: HashMap<usize, Rect>,
    free: Vec<Free>,
}

/// A letter seen on the page, before it is known whether it goes to `Page::loose`.
struct Free {
    letter: Loose,
    /// The object and the font.
    source: (usize, String),
    /// When the object is drawn.
    rank: usize,
    before: Gap,
    /// It is not in `Page::glyphs`.
    turned: bool,
}

/// PDFium draws a piece of text only as a whole. If one with turned letters became a picture because of an arrow in it,
/// a scene would show its letters twice, and hidden words would still be seen in the picture. So on a page that may go
/// to `regions` such an arrow is a letter. Gives the pieces that must not be drawn; everywhere else an arrow is a
/// drawing and no letter, as always.
fn keep_as_letters(free: &mut Vec<Free>) -> BTreeSet<usize> {
    let is_sign = |f: &Free| f.turned && matches!(f.letter.ch, '\u{2190}'..='\u{2BFF}');
    let mut kept = BTreeSet::new();
    if is_hard(free.iter().filter(|f| !is_sign(f)).map(|f| f.letter.angle)) {
        kept.extend(free.iter().filter(|f| f.turned && !is_sign(f)).map(|f| f.source.0));
    }
    free.retain(|f| !is_sign(f) || kept.contains(&f.source.0));
    kept
}

/// The letters a joined sign stands for.
fn parts(ch: &char) -> &[char] {
    match ch {
        'ﬀ' => &['f', 'f'],
        'ﬁ' => &['f', 'i'],
        'ﬂ' => &['f', 'l'],
        'ﬃ' => &['f', 'f', 'i'],
        'ﬄ' => &['f', 'f', 'l'],
        _ => std::slice::from_ref(ch),
    }
}

/// How far a letter takes the line, whatever its direction. PDFium gives only the upright box around the turned one;
/// the letter begins at (x, y) in it and reaches above and below its line by unknown amounts.
fn advance(m: &Matrix, b: &LooseBox, x: f32, y: f32) -> f32 {
    let (along, up) = (m.a.hypot(m.b).max(1e-6), m.c.hypot(m.d).max(1e-6));
    let (u, v) = ([m.a / along, m.b / along], [m.c / up, m.d / up]);
    // The box from the beginning of the letter: how far it goes back and forth by each axis.
    let reach = [[b.left - x, b.right - x], [b.bottom - y, b.top - y]];
    let main = usize::from(u[1].abs() > u[0].abs());
    let side = 1 - main;
    let far = |axis: usize| usize::from(u[axis] >= 0.0);
    // The side behind the letter is made by its height alone, and the same edge of it stands out in front.
    let edge = if v[side].abs() > 0.1 { reach[side][1 - far(side)] / v[side] } else { 0.0 };
    ((reach[main][far(main)] - edge * v[main]) / u[main]).max(0.0)
}

/// Letters that are turned, slanted or stand on a curve, in the order of the file.
///
/// PDFium puts letters that seem to lie in one line from left to right. At the bottom of a circle, where they run from
/// right to left, that swaps neighbours, so the order of drawing is taken instead.
fn loose_letters(mut free: Vec<Free>, found: &[Found]) -> Vec<Loose> {
    /// Less than this is an upright letter.
    const LEVEL: f32 = 0.05;
    let mut numbers: Vec<usize> = (0..free.len()).collect();
    numbers.sort_by_key(|n| free[*n].rank);
    // The space before a letter was put there for the neighbour it had.
    let moved: BTreeSet<usize> = numbers.windows(2).filter(|w| w[1] != w[0] + 1).map(|w| w[1]).collect();
    for n in moved {
        free[n].before = Gap::Guess;
    }
    free.sort_by_key(|f| f.rank);
    let drawn: BTreeSet<usize> =
        found.iter().filter(|f| matches!(f.what, What::Drawing { .. })).map(|f| f.object).collect();
    let mut all: Vec<Free> = Vec::with_capacity(free.len());
    for f in free {
        // Such an upright letter has become a part of a picture.
        if !f.turned && drawn.contains(&f.source.0) {
            continue;
        }
        let ch = f.letter.ch;
        let parts = parts(&ch);
        let width = f.letter.width / parts.len() as f32;
        for (n, &ch) in parts.iter().enumerate() {
            let before = if n == 0 { f.before } else { Gap::None };
            let letter = Loose { ch, width, at: ahead(&f.letter, width * n as f32), ..f.letter.clone() };
            all.push(Free { letter, source: f.source.clone(), before, ..f });
        }
    }
    let far = |a: &Loose, b: &Loose| (a.at[0] - b.at[0]).hypot(a.at[1] - b.at[1]);
    // One sign for several letters: PDFium gives all of them one place.
    let mut i = 0;
    while i < all.len() {
        let same = |f: &Free| f.source.0 == all[i].source.0 && far(&f.letter, &all[i].letter) < 0.01;
        let end = i + 1 + all[i + 1..].iter().take_while(|f| same(f)).count();
        let count = (end - i) as f32;
        for (n, f) in all[i..end].iter_mut().enumerate().filter(|_| count > 1.0) {
            f.letter.width /= count;
            f.letter.at = ahead(&f.letter, f.letter.width * n as f32);
        }
        i = end;
    }
    // On the top of a circle a letter or two stand upright: they are told by their neighbours.
    let slanted = |f: &Free| f.letter.angle.abs() > LEVEL;
    let near = |a: &Free, b: &Free| {
        let size = a.letter.style.size;
        slanted(b)
            && b.letter.angle.abs() < 30.0
            && far(&a.letter, &b.letter) < 2.0 * size
            && (b.letter.style.size - size).abs() < 0.5
    };
    let mut keep: Vec<bool> = all.iter().map(slanted).collect();
    for n in 0..all.len() {
        let around = n.saturating_sub(3)..(n + 4).min(all.len());
        keep[n] = keep[n] || around.into_iter().any(|o| near(&all[n], &all[o]));
    }
    let mut keep = keep.into_iter();
    all.retain(|_| keep.next().unwrap_or(false));
    // Bold made by printing twice.
    let mut twins: HashMap<(char, i32, i32), Vec<usize>> = HashMap::new();
    let mut out: Vec<Free> = Vec::with_capacity(all.len());
    for f in all {
        let l = &f.letter;
        let key = |dx: i32, dy: i32| (l.ch, (l.at[0] / 2.0) as i32 + dx, (l.at[1] / 2.0) as i32 + dy);
        let twin = (-1..=1)
            .flat_map(|dx| (-1..=1).map(move |dy| (dx, dy)))
            .filter_map(|(dx, dy)| twins.get(&key(dx, dy)))
            .flatten()
            .copied()
            .find(|n| {
                let o = &out[*n].letter;
                let turn = (o.angle - l.angle).abs();
                far(o, l) < 0.12 * l.style.size
                    && (o.style.size - l.style.size).abs() < 0.5
                    && turn.min(360.0 - turn) < 1.0
            });
        if let Some(n) = twin {
            out[n].letter.style.bold |= far(&out[n].letter, l) > 0.05;
            continue;
        }
        twins.entry(key(0, 0)).or_default().push(out.len());
        out.push(f);
    }
    // Laid out as one straight line for every line of the page, to measure the letters by the usual rules.
    let mut line: Vec<Glyph> = Vec::with_capacity(out.len());
    for n in 0..out.len() {
        let l = &out[n].letter;
        let size = l.style.size;
        let before = n.checked_sub(1).map(|p| &out[p].letter);
        // From the end of the letter before: along its line and across it.
        let step = before.map(|p| {
            let end = ahead(p, p.width);
            let (dx, dy) = (l.at[0] - end[0], l.at[1] - end[1]);
            let (sin, cos) = p.angle.to_radians().sin_cos();
            (dx * cos + dy * sin, dy * cos - dx * sin)
        });
        let next = step.filter(|(room, off)| off.abs() < 0.5 * size && *room > -0.5 * size && *room < 8.0 * size);
        let gap = match (next, out[n].before) {
            (Some((room, _)), Gap::Real) => room > 0.05 * size,
            (Some((room, _)), Gap::Guess) => room > 0.12 * size,
            (Some((room, _)), Gap::None) => room > 0.4 * size,
            // A new line.
            (None, before) => before == Gap::Real,
        };
        let (left, base) = match (next, line.last()) {
            (Some((room, _)), Some(p)) => (p.right + room, p.base),
            (_, p) => (0.0, p.map_or(0.0, |p| p.base + 10.0)),
        };
        let style = &l.style;
        let (ch, right) = (l.ch, left + l.width);
        let (bold, font) = (style.bold, style.font);
        line.push(Glyph { ch, left, right, base, size, bold, font, gap, ..Glyph::default() });
    }
    let (mut letters, source): (Vec<Loose>, Vec<_>) = out.into_iter().map(|f| (f.letter, f.source)).unzip();
    shape_letters(&mut line, &source);
    for (l, g) in letters.iter_mut().zip(line) {
        l.gap = g.gap;
        l.style.stretch = if g.stretch > 0.0 { g.stretch } else { 1.0 };
        l.style.spacing = g.track;
    }
    letters
}

/// A place on the line of the letter, this far from where it begins.
pub(crate) fn ahead(l: &Loose, way: f32) -> [f32; 2] {
    let (sin, cos) = l.angle.to_radians().sin_cos();
    [l.at[0] + way * cos, l.at[1] + way * sin]
}

/// A triangle or an arrow taken from a font with letters over it is a drawing, not text: a warning sign. So is a bracket
/// several lines high.
fn drawn_with_signs(
    glyphs: &mut Vec<Glyph>,
    source: &[(usize, String)],
    mut areas: HashMap<usize, Rect>,
    kept: &BTreeSet<usize>,
    found: &mut [Found],
) {
    areas.retain(|object, _| !kept.contains(object));
    if source.len() != glyphs.len() {
        return;
    }
    let mut taken: BTreeSet<usize> = areas.keys().copied().collect();
    let mut sizes: Vec<f32> = glyphs.iter().map(|g| g.size).collect();
    sizes.sort_by(f32::total_cmp);
    let usual = sizes.get(sizes.len() / 2).copied().unwrap_or(10.0);
    // A bracket several lines high belongs to no line, and a large sign to none either.
    let mut tall: BTreeMap<usize, bool> = BTreeMap::new();
    for (g, (object, _)) in glyphs.iter().zip(source) {
        let shape = matches!(g.ch, '{' | '}' | '[' | ']' | '(' | ')' | '|' | '\u{2190}'..='\u{2BFF}');
        *tall.entry(*object).or_insert(true) &= shape && g.size > 1.9 * usual;
    }
    taken.extend(tall.iter().filter(|(_, all)| **all).map(|(n, _)| *n));
    for (g, (object, _)) in glyphs.iter().zip(source) {
        if !matches!(g.ch, '\u{2190}'..='\u{2BFF}') || g.size < 14.0 {
            continue;
        }
        let r = Rect { left: g.left - 1.0, right: g.right + 1.0, top: g.base - g.size, bottom: g.base + 0.2 * g.size };
        let within = |o: &Glyph| r.has(o.left.midpoint(o.right), o.base - 0.3 * o.size);
        let mut over: BTreeMap<usize, bool> = BTreeMap::new();
        for (o, (n, _)) in glyphs.iter().zip(source).filter(|(_, s)| s.0 != *object) {
            let all = over.entry(*n).or_insert(true);
            *all &= within(o);
        }
        let before = taken.len();
        taken.extend(over.iter().filter(|(_, all)| **all).map(|(n, _)| *n));
        if taken.len() > before {
            taken.insert(*object);
        }
    }
    taken.retain(|object| !kept.contains(object));
    if taken.is_empty() {
        return;
    }
    for (g, (object, _)) in glyphs.iter().zip(source).filter(|(_, s)| taken.contains(&s.0)) {
        let r = Rect { left: g.left, right: g.right, top: g.base - g.size, bottom: g.base + 0.25 * g.size };
        areas.entry(*object).and_modify(|a| *a = a.union(&r)).or_insert(r);
    }
    let mut own = source.iter();
    glyphs.retain(|_| own.next().is_none_or(|s| !taken.contains(&s.0)));
    for f in found.iter_mut().filter(|f| taken.contains(&f.object)) {
        f.what = What::Drawing { hollow: false, white: false };
        f.rect = areas.get(&f.object).copied().unwrap_or(f.rect);
    }
}

/// How wide the letters are set against the font Word will use, and the extra room between them. Without this a text in
/// a narrow font would take more lines in Word.
fn shape_letters(glyphs: &mut [Glyph], source: &[(usize, String)]) {
    if source.len() != glyphs.len() {
        return;
    }
    let mut fonts: HashMap<&(usize, String), [f32; 3]> = HashMap::new();
    let mut names: HashMap<&str, [f32; 2]> = HashMap::new();
    for (g, from) in glyphs.iter().zip(source) {
        let Some(own) = fonts::width(g.font, g.bold, g.ch) else { continue };
        let (real, own) = (g.right - g.left, own * g.size);
        let f = fonts.entry(from).or_default();
        *f = [f[0] + real, f[1] + own, f[2] + 1.0];
        let n = names.entry(&from.1).or_default();
        *n = [n[0] + real, n[1] + own];
    }
    let ratio = |real: f32, own: f32| real / own.max(0.01);
    let mut i = 0;
    while i < glyphs.len() {
        let end = i + source[i..].iter().take_while(|s| **s == source[i]).count();
        let usual = names.get(source[i].1.as_str()).map_or(1.0, |n| ratio(n[0], n[1]));
        // A line squeezed on its own differs from the rest of the text in the same font.
        let own = fonts.get(&source[i]).filter(|f| f[2] >= 12.0).map(|f| ratio(f[0], f[1]));
        let k = own.filter(|o| (o - usual).abs() > 0.02).unwrap_or(usual);
        let k = if (k - 1.0).abs() < 0.012 { 1.0 } else { (k * 100.0).round() / 100.0 };
        let mut rooms: Vec<f32> = (i + 1..end)
            .filter(|n| !glyphs[*n].gap && (glyphs[*n].base - glyphs[*n - 1].base).abs() < 0.5)
            .map(|n| (glyphs[n].left - glyphs[n - 1].right) / glyphs[n].size.max(1.0))
            .filter(|r| r.abs() < 1.5)
            .collect();
        rooms.sort_by(f32::total_cmp);
        let track = rooms.get(rooms.len() / 2).copied().filter(|r| rooms.len() > 3 && r.abs() > 0.02).unwrap_or(0.0);
        for g in &mut glyphs[i..end] {
            g.stretch = k.clamp(0.4, 2.5);
            g.track = (track * g.size * 10.0).round() / 10.0;
        }
        i = end;
    }
}

/// Letters like handwriting reach over each other, so a space between them leaves less room than elsewhere. `blanks`:
/// the letters after a space of the file. Without it «Ivanov I.» is one word, and no search finds the name.
fn part_words(glyphs: &mut [Glyph], blanks: &BTreeSet<u32>) {
    for n in 1..glyphs.len() {
        let (before, g) = (&glyphs[n - 1], &glyphs[n]);
        let over = g.track < -0.04 * g.size && before.track < -0.04 * before.size;
        let room = g.left - before.right - g.track;
        if over && blanks.contains(&g.order) && (g.base - before.base).abs() < 0.5 * g.size && room > 0.08 * g.size {
            glyphs[n].gap = true;
        }
    }
}

/// «C O N T R A C T»: letters set wide apart. PDFium takes every distance for a space.
fn spread_words(glyphs: &mut [Glyph]) {
    let mut i = 0;
    while i < glyphs.len() {
        let same = |a: &Glyph, b: &Glyph| (a.base - b.base).abs() < 0.5 && b.left > a.left && a.size == b.size;
        let mut end = i + 1;
        while end < glyphs.len() && same(&glyphs[end - 1], &glyphs[end]) && glyphs[end].order > 0 {
            end += 1;
        }
        let line = &mut glyphs[i..end];
        let mut rooms: Vec<f32> = line.windows(2).map(|w| w[1].left - w[0].right).collect();
        let gaps = line.iter().skip(1).filter(|g| g.gap).count();
        // «60 · n · N»: a formula has its spaces, it is not a word.
        let letters = line.windows(2).any(|w| w[0].ch.is_alphabetic() && w[1].ch.is_alphabetic());
        let formula = !letters && line.iter().any(|g| "·×+=−".contains(g.ch));
        if line.len() >= 5 && !formula && gaps * 10 >= (line.len() - 1) * 7 {
            rooms.sort_by(f32::total_cmp);
            let usual = rooms[rooms.len() / 4];
            for n in 1..line.len() {
                let room = line[n].left - line[n - 1].right;
                line[n].gap = room > usual * 1.6 + 0.1 * line[n].size;
            }
        }
        i = end;
    }
}

/// Whether the page text can be trusted. If in doubt, no: a missed name is worse than an extra refusal.
fn quality(page: &Page, bad: usize, drawn: bool) -> Quality {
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
    // Over a scan only a stamp of a program or a page number is real text. A page of real text may lie on a picture.
    if pictured && (count < 150 || page.hidden.len() > count) {
        return Quality::Scan;
    }
    // Text may be drawn with curves instead of letters.
    if count == 0 && page.turned.is_empty() && (!page.images.is_empty() || !page.hidden.is_empty() || drawn) {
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
            ..Glyph::default()
        };
        Page { width: 600.0, height: 800.0, glyphs: text.chars().map(glyph).collect(), ..Page::default() }
    }

    #[test]
    fn a_formula_is_not_a_word_set_wide_apart() {
        let spaces = |text: &str, together: usize| {
            let mut at = 0.0;
            let mut glyphs: Vec<Glyph> = page(text).glyphs;
            for (n, g) in glyphs.iter_mut().enumerate() {
                let gap = n >= together;
                at += if gap { 2.75 } else { 0.0 };
                (g.left, g.right, g.order, g.gap) = (at, at + 5.0, n as u32, gap);
                at += 5.0;
            }
            spread_words(&mut glyphs);
            glyphs.iter().filter(|g| g.gap).count()
        };
        assert_eq!(spaces("60·n·N·k", 2), 6);
        assert_eq!(spaces("CONTRACT", 1), 0);
    }

    #[test]
    fn a_space_between_letters_that_overlap_is_kept() {
        let word = |track: f32, gap: f32| {
            let mut all: Vec<Glyph> = Vec::new();
            for (n, ch) in "namei".chars().enumerate() {
                let left = all.last().map_or(0.0, |g: &Glyph| g.right + if n == 4 { gap } else { track });
                all.push(Glyph {
                    ch,
                    left,
                    right: left + 8.0,
                    size: 15.0,
                    track,
                    order: n as u32 + 1,
                    ..Glyph::default()
                });
            }
            part_words(&mut all, &BTreeSet::from([5]));
            all.iter().map(|g| g.gap).collect::<Vec<_>>()
        };
        assert_eq!(word(-1.2, 0.3), [false, false, false, false, true]);
        assert_eq!(word(-1.2, -1.2), [false; 5], "no room at all");
        assert_eq!(word(0.0, 0.3), [false; 5], "letters side by side: as before");
    }

    #[test]
    fn a_white_figure_does_not_hide_what_is_drawn_over_it() {
        let ring = |object, r: f32, white| Found {
            object,
            rect: Rect { left: 200.0 - r, top: 200.0 - r, right: 200.0 + r, bottom: 200.0 + r },
            solid: false,
            what: What::Drawing { hollow: white, white },
        };
        let sheet = Rect { left: 0.0, top: 0.0, right: 600.0, bottom: 800.0 };
        // A disc, its white hole and the hub in the hole.
        let groups = gather(&[ring(1, 46.0, false), ring(2, 31.0, true), ring(3, 10.0, false)], &sheet, &|_| false);
        assert_eq!(groups.iter().map(|g| g.parts.clone()).collect::<Vec<_>>(), [[0, 1, 2]]);
        // Nothing drawn before it: a frame on the paper, and the things in it are not a part of it.
        let groups = gather(&[ring(2, 31.0, true), ring(3, 10.0, false)], &sheet, &|_| false);
        assert_eq!(groups.iter().map(|g| g.parts.clone()).collect::<Vec<_>>(), [[0], [1]]);
    }

    #[test]
    fn unreliable_text_is_not_trusted() {
        assert_eq!(quality(&page("Договор"), 0, false), Quality::Text);
        assert_eq!(quality(&page("Perché la società è già"), 0, false), Quality::Text);
        assert_eq!(quality(&page("Äîãîâîð"), 0, false), Quality::Broken);
        assert_eq!(quality(&page("Договор"), 2, false), Quality::Broken);
        let hidden = page("Договор").glyphs;
        assert_eq!(quality(&Page { hidden, ..page("") }, 0, false), Quality::Scan);
        assert_eq!(quality(&page(""), 0, true), Quality::Scan);
        let whole = Rect { left: 0.0, top: 0.0, right: 600.0, bottom: 700.0 };
        assert_eq!(quality(&Page { images: vec![whole], ..page("Договор") }, 0, false), Quality::Scan);
        let long = page(&"Договор".repeat(50));
        assert_eq!(quality(&Page { images: vec![whole], ..long }, 0, false), Quality::Text);
    }

    #[test]
    fn missing_library_is_reported() {
        assert_eq!(read(Path::new("/нет/такой.so"), b"", |_, _| (), |_, _| true).unwrap_err(), PdfError::NoLibrary);
    }

    /// A file of one page with these contents; `objects` go after the font, from number 5.
    fn file(contents: &str, resources: &str, objects: &[String]) -> Vec<u8> {
        let mut all = vec![
            "<</Type/Catalog/Pages 2 0 R>>".to_string(),
            "<</Type/Pages/Kids[3 0 R]/Count 1>>".to_string(),
            format!("<</Type/Page/Parent 2 0 R/MediaBox[0 0 400 400]/Contents 4 0 R/Resources<<{resources}>>>>"),
            format!("<</Length {}>>stream\n{contents}\nendstream", contents.len()),
        ];
        all.extend_from_slice(objects);
        let mut out = String::from("%PDF-1.4\n");
        let mut places = Vec::new();
        for (n, o) in all.iter().enumerate() {
            places.push(out.len());
            out += &format!("{} 0 obj{o}endobj\n", n + 1);
        }
        let at = out.len();
        out += &format!("xref\n0 {}\n0000000000 65535 f \n", all.len() + 1);
        places.iter().for_each(|p| out += &format!("{p:010} 00000 n \n"));
        out += &format!("trailer<</Size {}/Root 1 0 R>>\nstartxref\n{at}\n%%EOF", all.len() + 1);
        out.into_bytes()
    }

    #[test]
    fn a_stamp_does_not_hide_the_text_and_a_patch_does() {
        // Needs the library: the build machine sets the variable.
        let Ok(library) = std::env::var("SHIRMA_PDFIUM") else { return };
        // Three words; a picture with a transparent mask over the second, the same without a mask over the third.
        let contents = "BT /F 12 Tf 20 300 Td (First) Tj 0 -100 Td (Second) Tj 0 -100 Td (Third) Tj ET \
            q 80 0 0 40 10 190 cm /A Do Q q 80 0 0 40 10 90 cm /B Do Q 0 0 1 rg 200 200 m 260 200 l 230 260 l f";
        let picture = |more: &str, colour: &str| {
            format!(
                "<</Type/XObject/Subtype/Image/Width 1/Height 1/BitsPerComponent 8/ColorSpace/DeviceGray\
                 /Filter/ASCIIHexDecode{more}/Length 3>>stream\n{colour}>\nendstream"
            )
        };
        let objects = [picture("/SMask 7 0 R", "80"), picture("", "80"), picture("", "20")];
        let resources = "/Font<</F<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>>>/XObject<</A 5 0 R/B 6 0 R>>";
        let data = file(contents, resources, &objects);
        let pages = read(Path::new(&library), &data, |_, _| (), |_, _| true).unwrap();
        let text = |g: &[Glyph]| g.iter().map(|g| g.ch).collect::<String>();
        assert_eq!(text(&pages[0].glyphs), "FirstSecond");
        assert_eq!(text(&pages[0].hidden), "Third");
        // The stamp, the patch and the triangle, each with its own pixels.
        assert_eq!(pages[0].art.len(), 3);
        let triangle = pages[0].art.iter().find(|a| a.rect.left > 150.0).unwrap();
        assert!((triangle.rect.width() - 60.0).abs() < 2.0 && triangle.bytes.starts_with(b"\x89PNG"));
    }

    #[test]
    fn a_page_is_told_from_a_photo() {
        let pixels = |ink: fn(usize) -> u8| Pixels {
            width: 100,
            height: 100,
            data: (0..10_000).flat_map(|i| [ink(i), ink(i), ink(i), 255]).collect(),
            left: 0.0,
            top: 0.0,
            scale: 1.0,
        };
        assert!(pixels(|i| if i % 10 == 0 { 20 } else { 240 }).paper().is_some());
        assert!(pixels(|i| (i * 7 % 256) as u8).paper().is_none());
        assert!(pixels(|_| 255).paper().is_none());
    }

    #[test]
    fn a_page_keeps_how_well_its_pictures_were_read() {
        use crate::blocks::{Block, Para, Run, Style};
        let rect = Rect { left: 0.0, top: 0.0, right: 200.0, bottom: 100.0 };
        let art = Art { rect, bytes: vec![], format: Format::Png, text: vec![], sure: None };
        let paper = |n| Paper(n, Picture { width: 1, height: 1, data: vec![255; 3] });
        let mut p = Page { art: vec![art; 3], papers: (0..3).map(paper).collect(), ..page("Договор") };
        let mut sure = [Some(0.95), None, Some(0.85)].into_iter();
        let least = p.read_pictures(|_, _| {
            let text = "Паспорт выдан Ленинским отделом города Минска давно".to_string();
            let runs = vec![Run { text, style: Style::default() }];
            Some((vec![Block::Para(Para { runs, ..Para::default() })], sure.next()??))
        });
        assert_eq!(least, Some(0.85));
        let saved: Page = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        assert_eq!(saved.art.iter().map(|a| a.sure).collect::<Vec<_>>(), [Some(0.95), None, Some(0.85)]);
        assert!(saved.art[1].text.is_empty() && !p.has_papers());
    }

    /// One page with these lines of text: the letters, where they begin (from the bottom, as in the file) and the angle.
    fn turned_page(words: &[(&str, f32, f32, f32)], more: &str) -> Option<Page> {
        // Needs the library: the build machine sets the variable.
        let library = std::env::var("SHIRMA_PDFIUM").ok()?;
        let mut contents = String::from("BT /F 10 Tf ");
        for (text, x, y, angle) in words {
            let (sin, cos) = (-angle).to_radians().sin_cos();
            contents += &format!("{cos:.6} {sin:.6} {:.6} {cos:.6} {x} {y} Tm ({text}) Tj ", -sin);
        }
        contents += &format!("{more} ET");
        let resources = "/Font<</F<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>\
            /S<</Type/Font/Subtype/Type1/BaseFont/Symbol>>>>";
        let data = file(&contents, resources, &[]);
        read(Path::new(&library), &data, |_, _| (), |_, _| true).ok()?.pop()
    }

    #[test]
    fn turned_letters_keep_their_angles() {
        let words = [
            ("Level", 20.0, 380.0, 0.0),
            ("Rising up", 40.0, 200.0, -90.0),
            ("Falling", 80.0, 300.0, 90.0),
            ("Head", 300.0, 300.0, 180.0),
            ("Slant", 150.0, 150.0, -45.0),
            ("Tilted", 200.0, 100.0, 5.0),
        ];
        let Some(page) = turned_page(&words, "") else { return };
        let at = |angle: f32| page.loose.iter().filter(|l| (l.angle - angle).abs() < 0.05).collect::<Vec<_>>();
        let text = |angle: f32| {
            at(angle).iter().flat_map(|l| l.gap.then_some(' ').into_iter().chain([l.ch])).collect::<String>()
        };
        for (word, _, _, angle) in &words[1..] {
            assert_eq!(text(*angle).trim(), *word);
        }
        assert_eq!(page.loose.len(), words[1..].iter().map(|w| w.0.replace(' ', "").len()).sum::<usize>());
        // The slightly slanted ones are ordinary letters too, under the same numbers.
        let both = page.loose.iter().filter(|l| page.glyphs.iter().any(|g| g.order == l.order && g.ch == l.ch));
        assert_eq!(both.count(), 6);
        assert_eq!(page.glyphs.len(), 11);
        assert_eq!(page.aside.iter().map(|a| a.text.replace(' ', "").len()).sum::<usize>(), 24);
        // An "l" of Helvetica is 0.222 of the size wide in any direction.
        let thin: Vec<f32> = page.loose.iter().filter(|l| l.ch == 'l').map(|l| l.width).collect();
        assert!(thin.len() == 4 && thin.iter().all(|w| (w - 2.22).abs() < 0.03), "{thin:?}");
        let first = at(180.0)[0];
        assert!((first.at[0] - 300.0).abs() < 0.02 && (first.at[1] - 100.0).abs() < 0.02);
        assert!((first.style.size - 10.0).abs() < 0.01 && first.style.font == "Arial");
        // Each letter begins where the one before ends.
        let slant = at(-45.0);
        assert!(slant.windows(2).all(|w| {
            let end = ahead(w[0], w[0].width);
            (end[0] - w[1].at[0]).hypot(end[1] - w[1].at[1]) < 0.05
        }));
    }

    #[test]
    fn the_upright_letter_of_an_arc_is_not_lost() {
        let arc = |angle: f32| {
            let (sin, cos) = angle.to_radians().sin_cos();
            (200.0 + 60.0 * sin, 200.0 + 60.0 * cos, angle)
        };
        let words: Vec<(&str, f32, f32, f32)> = ["A", "B", "C", "D", "E"]
            .iter()
            .zip([-24.0, -12.0, 0.0, 12.0, 24.0])
            .map(|(ch, a)| (*ch, arc(a).0, arc(a).1, arc(a).2))
            .collect();
        let mut words = words;
        words.push(("Upright", 20.0, 20.0, 0.0));
        let Some(page) = turned_page(&words, "") else { return };
        assert_eq!(page.loose.iter().map(|l| l.ch).collect::<String>(), "ABCDE");
        assert_eq!(page.loose[2].angle, 0.0);
    }

    #[test]
    fn no_letter_known_as_text_is_left_in_a_picture() {
        // An arrow in one piece with letters, and an arrow alone.
        let arrows = "/S 10 Tf 0 1 -1 0 80 200 Tm (\\256abg) Tj 0 1 -1 0 120 200 Tm (\\256) Tj";
        let read = |words: &[(&str, f32, f32, f32)]| turned_page(words, arrows);
        let Some(easy) = read(&[("Seen", 40.0, 200.0, -90.0)]) else { return };
        let text = |p: &Page| p.loose.iter().map(|l| l.ch).collect::<String>();
        assert_eq!((text(&easy).as_str(), easy.art.len()), ("Seenαβγ", 2), "an ordinary page stays as it was");
        let hard = read(&[("ManyLettersOnTheirSide", 40.0, 200.0, -90.0)]).unwrap();
        assert_eq!(text(&hard), "ManyLettersOnTheirSide→αβγ");
        assert_eq!(hard.art.len(), 1);
        for l in &hard.loose {
            assert!(!hard.art.iter().any(|a| a.rect.has(l.at[0], l.at[1])), "{}", l.ch);
        }
    }

    #[test]
    fn unseen_letters_are_not_loose() {
        let more = "1 g 0 1 -1 0 80 200 Tm (White) Tj 0 g 3 Tr 0 1 -1 0 120 200 Tm (Unseen) Tj";
        let Some(page) = turned_page(&[("Seen", 40.0, 200.0, -90.0)], more) else { return };
        assert_eq!(page.loose.iter().map(|l| l.ch).collect::<String>(), "Seen");
    }

    #[test]
    fn letters_drawn_twice_or_with_one_sign_are_put_right() {
        let free = |ch, x: f32, object| {
            let style = Style { size: 10.0, font: "Arial", ..Style::default() };
            let letter = Loose { ch, at: [x, 50.0], angle: 180.0, width: 6.0, style, ..Loose::default() };
            Free { letter, source: (object, "F".into()), rank: object, before: Gap::None, turned: true }
        };
        // "of" twice, a little aside; then "fi" as one sign; the last word was drawn before all of them.
        let all = vec![free('o', 90.0, 2), free('f', 84.0, 2), free('o', 89.7, 3), free('f', 83.7, 3)];
        let all = all.into_iter().chain([free('f', 60.0, 4), free('i', 60.0, 4), free('a', 99.0, 1)]).collect();
        let out = loose_letters(all, &[]);
        assert_eq!(out.iter().map(|l| l.ch).collect::<String>(), "aoffi");
        assert_eq!(out.iter().map(|l| l.style.bold).collect::<Vec<_>>(), [false, true, true, false, false]);
        assert_eq!(out.iter().map(|l| l.width).collect::<Vec<_>>(), [6.0, 6.0, 6.0, 3.0, 3.0]);
        assert!((out[4].at[0] - 57.0).abs() < 0.001);
    }

    #[test]
    fn a_page_saved_before_there_were_loose_letters_opens() {
        let l = Loose { ch: 'a', at: [1.0, 2.0], angle: 45.0, width: 5.0, order: 3, ..Loose::default() };
        let p = Page { loose: vec![l], ..page("Договор") };
        let mut saved = serde_json::to_value(&p).unwrap();
        let back: Page = serde_json::from_str(&saved.to_string()).unwrap();
        assert_eq!(back.loose, p.loose);
        saved.as_object_mut().unwrap().remove("loose").unwrap();
        let old: Page = serde_json::from_str(&saved.to_string()).unwrap();
        assert!(old.loose.is_empty() && old.glyphs == p.glyphs);
    }
}
