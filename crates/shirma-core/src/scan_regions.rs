//! Where on a sheet the stamps and pictures are, by PP-DocLayoutV4. Without the model everything still works, but
//! a grey stamp is then told from print only by how badly it reads.

use crate::ocr::Picture;
use crate::pdf::Rect;
use ort::session::Session;
use ort::value::Tensor;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Seal,
    Image,
}

const SIDE: usize = 800;

/// `None` when the model answered something unexpected.
pub(crate) fn find(model: &mut Session, picture: &Picture) -> Option<Vec<(Kind, Rect)>> {
    let small = picture.resized(SIDE, SIDE);
    let mut input = Vec::with_capacity(SIDE * SIDE * 3);
    // The model wants red first, the picture has blue first.
    for c in [2, 1, 0] {
        input.extend(small.data.iter().skip(c).step_by(3).map(|v| f32::from(*v) / 255.0));
    }
    let scale = [SIDE as f32 / picture.height as f32, SIDE as f32 / picture.width as f32];
    let image = Tensor::from_array(([1, 3, SIDE, SIDE], input)).ok()?;
    let shape = Tensor::from_array(([1, 2], vec![SIDE as f32; 2])).ok()?;
    let factor = Tensor::from_array(([1, 2], scale.to_vec())).ok()?;
    crate::speed::step();
    let out = model.run(ort::inputs!["image" => image, "im_shape" => shape, "scale_factor" => factor]).ok()?;
    let (_, rows) = out[0].try_extract_tensor::<f32>().ok()?;
    let mut found = Vec::new();
    for row in rows.as_chunks::<10>().0 {
        // Numbers of the classes in the list of the model.
        let kind = match row[0] as i32 {
            20 if row[1] > 0.45 => Kind::Seal,
            3 | 9 | 13 | 14 if row[1] > 0.6 => Kind::Image,
            _ => continue,
        };
        let edge = |n: usize, f: fn(f32, f32) -> f32| (1..4).map(|i| row[2 + n + i * 2]).fold(row[2 + n], f);
        found.push((
            kind,
            Rect {
                left: edge(0, f32::min),
                top: edge(1, f32::min),
                right: edge(0, f32::max),
                bottom: edge(1, f32::max),
            },
        ));
    }
    Some(found)
}
