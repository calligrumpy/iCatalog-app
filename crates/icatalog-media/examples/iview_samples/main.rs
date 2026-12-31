//! Generate disposable, synthetic iView inputs. No originals or catalogues are read.
mod generate;

use std::{env, path::Path};

fn main() -> generate::Result<()> {
    let args = env::args_os()
        .skip(1)
        .map(|s| s.into_string().map_err(|_| "expected UTF-8 selectors"))
        .collect::<Result<Vec<_>, _>>()?;
    let (action, selectors) = args.split_first().ok_or("expected list or generate")?;
    let cases = generate::select(selectors)?;
    match action.as_str() {
        "list" => {
            for case in cases {
                println!("{:8} {:22} {}", case.group(), case.name, case.writer());
            }
        }
        "generate" => {
            let root = Path::new("target");
            std::fs::create_dir_all(root)?;
            let output = generate::build(root, &cases)?;
            let dir = root.join(output.file_name().ok_or("missing output directory name")?);
            println!(
                "Generated {} entries in {}/originals",
                cases.len(),
                dir.display()
            );
            println!("Transfer archive: {}/iview-samples.zip", dir.display());
            println!("work={}", dir.display());
        }
        _ => return Err("expected list or generate".into()),
    }
    Ok(())
}
