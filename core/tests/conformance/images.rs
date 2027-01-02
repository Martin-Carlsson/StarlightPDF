//! The `image_frames` cases, and how the images a form paints are read.

use starlightpdf::document::Document;
use starlightpdf::images::{ImageFrame, image_frames};
use starlightpdf::objects::ObjectId;

use crate::{
    Failure, IDENTITY, Object, entry, failed, from_bytes, image_value, number, object_at, painted,
    resolve, round, shown, stream_bytes, within_ctm, xobject,
};

/// What `read` gives of each image the form `id` paints, in order, `;`-separated, where `ctm` is in effect at the form's
/// `Do`.
///
/// Its `Matrix` counts into `matrix` (ISO 32000-2:2020, 8.10.1).
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure if `id` is no form `XObject` or paints no image, or
/// anything else, that the runner can read.
pub(crate) fn form(
    document: &Document,
    id: ObjectId,
    read: &str,
    ctm: [f64; 6],
) -> Result<String, Failure> {
    let dictionary = object_at(document, id)?;
    if !matches!(entry(dictionary.clone(), "Subtype"), Some(Object::Name(subtype)) if subtype == "Form")
    {
        return Err(Failure::Case(format!(
            "{} {} is not a form XObject",
            id.number, id.generation
        )));
    }
    let start = match entry(dictionary.clone(), "Matrix") {
        None => within_ctm(&IDENTITY.map(|value| value.to_string()), ctm)?,
        given @ Some(_) => match resolve(document, given)? {
            Object::Array(items) => {
                let operands = items
                    .into_iter()
                    .map(|item| number(Some(item)))
                    .collect::<Result<Vec<String>, Failure>>()?;
                within_ctm(&operands, ctm)?
            }
            Object::Dictionary(_) | Object::Name(_) | Object::Other(_) | Object::Reference(_) => {
                return Err(Failure::Case(String::from("Matrix is not an array")));
            }
        },
    };
    let content = stream_bytes(document, id, true)?;
    painted(&String::from_utf8_lossy(&content), start)?
        .into_iter()
        .map(|(label, at)| {
            let image = xobject(document, dictionary.clone(), &label)?;
            image_value(document, image, read, Some(&shown(at)))
        })
        .collect::<Result<Vec<String>, Failure>>()
        .map(|values| values.join(";"))
}

/// The count, then the frames of the image file the one argument names, each as [`listed`] gives it, `;`-separated; a
/// failing call's code after the frames read before it.
///
/// # Errors
///
/// Unless there is one argument, naming a file that can be read.
pub(crate) fn frames(args: &[&str], expected: &str) -> Result<String, String> {
    let &[path] = args else {
        return Err(String::from("image_frames takes one path"));
    };
    let source = match from_bytes(path) {
        Ok(source) => source,
        Err(Failure::Pdf(error)) => return Ok(failed(&error, expected)),
        Err(Failure::Case(why)) => return Err(format!("image_frames: {why}")),
    };
    let found = match image_frames(&source) {
        Ok(found) => found,
        Err(error) => return Ok(failed(&error, expected)),
    };
    let mut parts = vec![found.count().to_string()];
    loop {
        match found.next() {
            Ok(Some(frame)) => parts.push(listed(&frame)),
            Ok(None) => return Ok(parts.join(";")),
            Err(error) => {
                parts.push(failed(&error, expected));
                return Ok(parts.join(";"));
            }
        }
    }
}

/// `frame` as `WIDTH HEIGHT HORIZONTAL VERTICAL`, each resolution rounded to 4 fraction digits, or `-` without one.
fn listed(frame: &ImageFrame) -> String {
    let resolution = |value: Option<f64>| value.map_or_else(|| String::from("-"), round);
    format!(
        "{} {} {} {}",
        frame.width,
        frame.height,
        resolution(frame.horizontal_resolution),
        resolution(frame.vertical_resolution)
    )
}
