use std::io::{self, Write};
use std::path::Path;
use std::process::ExitCode;

fn main() -> io::Result<ExitCode> {
    let mut status = ExitCode::SUCCESS;
    let mut output = io::stdout().lock();
    for arg in std::env::args_os().skip(1) {
        let path = Path::new(&arg);
        let d = match std::fs::read(path) {
            Ok(data) => data,
            Err(error) => {
                writeln!(io::stderr(), "cannot read {path:?}: {error}")?;
                status = ExitCode::FAILURE;
                continue;
            }
        };
        match ivc::parse(&d) {
            Ok(c) => {
                writeln!(
                    output,
                    "{}: items={} trailer={:x}",
                    path.display(),
                    c.items.len(),
                    c.trailer.chunk_start
                )?;
                for i in &c.items {
                    writeln!(
                        output,
                        "  {:#x}+{:#x} {} | {} | {:?} {} {}x{} jpeg={} tail={:?}",
                        i.offset,
                        i.len,
                        i.path,
                        i.name,
                        String::from_utf8_lossy(&i.format),
                        i.file_size,
                        i.width,
                        i.height,
                        i.jpeg.is_some(),
                        i.tail_blocks
                            .iter()
                            .map(|b| String::from_utf8_lossy(&b.kind).into_owned())
                            .collect::<Vec<_>>()
                    )?;
                }
                for ch in &c.chunks {
                    writeln!(
                        output,
                        "  chunk {:?} @{:#x} len {}",
                        String::from_utf8_lossy(&ch.kind),
                        ch.offset,
                        ch.payload.len()
                    )?;
                }
            }
            Err(error) => {
                writeln!(io::stderr(), "cannot parse {path:?}: {error}")?;
                status = ExitCode::FAILURE;
            }
        }
    }
    Ok(status)
}
