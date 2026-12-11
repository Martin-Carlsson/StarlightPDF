//! Work of painting shadings and choosing colour spaces.

extern crate alloc;

use alloc::sync::Arc;
use core::error::Error;

use starlightpdf::document::{Document, OpenOptions, PageOptions};
use starlightpdf::input::{BytesSourceOptions, Source};
use starlightpdf::output::{MemorySinkOptions, Sink};
use starlightpdf::rendering::RenderOptions;

/// The samples of a sampled function: one input, three outputs of 8 bits.
const SAMPLES: usize = 0x1_0000;

/// A quarter of the pixels a smooth shading fills.
const QUARTER: u64 = 100 * 100;

/// A stream object of `entries` and `data`.
fn stream(entries: &str, data: &[u8]) -> Vec<u8> {
    [
        format!("<< {entries} /Length {} >>\nstream\n", data.len()).as_bytes(),
        data,
        b"\nendstream",
    ]
    .concat()
}

/// A file of one page of `side` points square, its `resources`, `content` and objects 5 on (ISO 32000-2:2020, 7.5).
fn pdf(side: u32, resources: &str, content: &str, objects: &[Vec<u8>]) -> Vec<u8> {
    let head = [
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {side} {side}] /Resources << {resources} >> \
             /Contents 4 0 R >>"
        )
        .into_bytes(),
        stream("", content.as_bytes()),
    ];
    let mut file = b"%PDF-1.7\n".to_vec();
    let mut table = b"0000000000 65535 f \n".to_vec();
    for (object, number) in head.iter().chain(objects).zip(1_u32..) {
        table.extend_from_slice(format!("{:010} 00000 n \n", file.len()).as_bytes());
        file.extend_from_slice(format!("{number} 0 obj\n").as_bytes());
        file.extend_from_slice(object);
        file.extend_from_slice(b"\nendobj\n");
    }
    let count = objects.len().saturating_add(5);
    let start = file.len();
    file.extend_from_slice(format!("xref\n0 {count}\n").as_bytes());
    file.extend(table);
    file.extend_from_slice(
        format!("trailer\n<< /Size {count} /Root 1 0 R >>\nstartxref\n{start}\n%%EOF\n").as_bytes(),
    );
    file
}

/// The work units rendering the first page of `file` charges.
fn work(file: Vec<u8>) -> Result<u64, Box<dyn Error>> {
    let mut options = BytesSourceOptions::default();
    options.bytes = Arc::new(file);
    let document = Document::open(
        &Source::from_bytes(&options)?,
        None,
        &OpenOptions::default(),
    )?;
    let page = document.page(&PageOptions::default())?;
    let sink = Sink::in_memory(&MemorySinkOptions::default())?;
    let start = starlightpdf::work_spent();
    page.render(&sink, None, &RenderOptions::default())?;
    Ok(starlightpdf::work_spent().saturating_sub(start))
}

/// A page of 8 x 8 points that `sh` paints `count` times with an axial shading whose function is sampled
/// (7.10.2, 8.7.4.5.3).
fn axial(count: usize) -> Vec<u8> {
    let samples = vec![0x80_u8; SAMPLES.saturating_mul(3)];
    let entries = format!(
        "/FunctionType 0 /Domain [0 1] /Range [0 1 0 1 0 1] /Size [{SAMPLES}] /BitsPerSample 8"
    );
    pdf(
        8,
        "/Shading << /S 5 0 R >>",
        &"/S sh\n".repeat(count),
        &[
            b"<< /ShadingType 2 /ColorSpace /DeviceRGB /Coords [0 0 8 0] /Function 6 0 R >>"
                .to_vec(),
            stream(&entries, &samples),
        ],
    )
}

/// A page of 200 x 200 points in a Separation space whose tint transformation runs `steps` more operators
/// (8.6.6.4, 7.10.5): with `fills` none, a function-based shading of x + y / 1000 fills it, a value per pixel; else
/// that many fills, up to 2, of a colour each.
fn tinted(steps: usize, fills: usize) -> Vec<u8> {
    let program = format!("{{ {}dup dup }}", "1 mul ".repeat(steps));
    let space = "[/Separation /Spot /DeviceRGB 6 0 R]";
    let (resources, content, first) = if fills == 0 {
        let shading = format!(
            "<< /ShadingType 1 /ColorSpace {space} /Matrix [200 0 0 200 0 0] /Function 7 0 R >>"
        );
        ("/Shading << /S 5 0 R >>", "/S sh".to_owned(), shading)
    } else {
        let painted = ["0.1 scn 0 0 200 200 re f ", "0.2 scn 0 0 200 200 re f "];
        let content = format!(
            "/C cs {}",
            painted.get(..fills).unwrap_or_default().concat()
        );
        ("/ColorSpace << /C 5 0 R >>", content, space.to_owned())
    };
    pdf(
        200,
        resources,
        &content,
        &[
            first.into_bytes(),
            stream(
                "/FunctionType 4 /Domain [0 1] /Range [0 1 0 1 0 1]",
                program.as_bytes(),
            ),
            stream(
                "/FunctionType 4 /Domain [0 1 0 1] /Range [0 1]",
                b"{ 0.001 mul add }",
            ),
        ],
    )
}

/// A shading's function is read once, not at each paint: 64 more paints cost less than reading its samples once.
#[test]
fn shading_function_is_read_once() -> Result<(), Box<dyn Error>> {
    let once = work(axial(1))?;
    let added = work(axial(65))?.saturating_sub(once);
    let bytes = u64::try_from(SAMPLES.saturating_mul(3))?;
    if added > bytes {
        return Err(format!("{added} units for 64 paints of {bytes} bytes of samples").into());
    }
    Ok(())
}

/// A smooth shading's colours repeat in steps, as a ramp's do: over 40,000 pixels, each of its own value, a longer
/// tint transformation costs at most as much more as running it for a quarter of them, besides reading it; with a
/// conversion per pixel, about half.
#[test]
fn smooth_shading_converts_each_step_once() -> Result<(), Box<dyn Error>> {
    let longer = |fills| -> Result<u64, Box<dyn Error>> {
        Ok(work(tinted(200, fills))?.saturating_sub(work(tinted(0, fills))?))
    };
    let (read, shaded) = (longer(1)?, longer(0)?);
    let run = longer(2)?.saturating_sub(read);
    let converted = shaded.saturating_sub(read);
    if converted > run.saturating_mul(QUARTER) {
        return Err(format!("{converted} units more shaded, {run} per colour").into());
    }
    Ok(())
}

/// A page of `count` fills, each choosing an Indexed space of 256 colours whose table is a stream (8.6.6.3), or
/// where not `indexed` `DeviceRGB`.
fn indexed(count: usize, indexed: bool) -> Vec<u8> {
    let table: Vec<u8> = (0..=255_u8).flat_map(|index| [index, 0, 0]).collect();
    let fill = if indexed {
        "/C cs 7 sc 0 0 1 1 re f\n"
    } else {
        "/DeviceRGB cs 1 0 0 sc 0 0 1 1 re f\n"
    };
    pdf(
        8,
        "/ColorSpace << /C 5 0 R >>",
        &fill.repeat(count),
        &[
            b"[/Indexed /DeviceRGB 255 6 0 R]".to_vec(),
            stream("", &table),
        ],
    )
}

/// A colour space is read once, not at each `cs`: 64 more choices of one cost less, beyond choosing `DeviceRGB`, than
/// reading its table each time would: a reference resolved (1,024 units) and its 768 bytes.
#[test]
fn colour_space_is_read_once() -> Result<(), Box<dyn Error>> {
    let added = |chosen| -> Result<u64, Box<dyn Error>> {
        Ok(work(indexed(65, chosen))?.saturating_sub(work(indexed(1, chosen))?))
    };
    let more = added(true)?.saturating_sub(added(false)?);
    if more > 64 * (1024 + 768) {
        return Err(format!("{more} units more for 64 choices of a table of 768 bytes").into());
    }
    Ok(())
}
