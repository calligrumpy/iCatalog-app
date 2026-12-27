//! Extract a saved PNG and optionally compare a reference export.
mod common;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    common::extract(
        "usage: reb_preview input.reb new-output.png [reference.png]",
        |bytes| {
            let saved = icatalog_media::reb::extract_preview(bytes)?;
            Ok((saved.png, saved.canvas_width, saved.canvas_height))
        },
    )
}
