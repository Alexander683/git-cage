//! Compile into the fixture repository, then copy under each host's executable name.
use std::{env, fs, io, path::Path, process, thread, time::Duration};

fn main() -> io::Result<()> {
    let cwd = env::current_dir()?;
    let argv: Vec<_> = env::args().collect();
    let name = Path::new(&argv[0]).file_stem().unwrap().to_str().unwrap();
    let prompt = argv.last().unwrap();
    let args = &argv[1..];
    let uuid = if prompt == "review" {
        "76543210-abcd-4321-9876-6789abcdef01"
    } else {
        "01234567-89ab-4cde-8123-0123456789ab"
    };
    let json = args.iter().any(|arg| arg == "--json");
    match name {
        "codex" if json => println!(r#"{{"type":"thread.started","thread_id":"{uuid}"}}"#),
        "codex" if prompt != "silent" => {
            println!("\x1b[1mOpenAI Codex v0.179.0\x1b[0m\n--------");
            println!("workdir: {}\nmodel: fake", cwd.display());
            println!("\x1b[1msession id:\x1b[0m {uuid}\n--------\nuser\n{prompt}");
        }
        "dsh" if json => println!(r#"{{"type":"session","sessionId":"session-123"}}"#),
        "gemini" if args.iter().any(|a| a == "stream-json") => {
            println!(r#"{{"type":"init","session_id":"{uuid}"}}"#);
        }
        "opencode" if args.iter().any(|a| a == "--format=json") => {
            println!(r#"{{"type":"step_start","sessionID":"ses_abc"}}"#);
        }
        _ => println!("ok"),
    }
    fs::write("invocation.txt", args.join("\n"))?;
    match prompt.as_str() {
        "review" => fs::write("review.txt", "kept")?,
        "nonzero" => process::exit(13),
        "sleep" => thread::sleep(Duration::from_secs(45)),
        "worker-error" => {
            // A non-directory at the task's private tmp path fails worker cleanup
            // after the handshake and child exit. Touch only this test fixture.
            let tmp = cwd
                .parent()
                .unwrap()
                .parent()
                .unwrap()
                .join("tmp")
                .join("core");
            assert_eq!(env::temp_dir().canonicalize()?, tmp.canonicalize()?);
            fs::remove_dir(&tmp)?;
            fs::write(tmp, "fixture")?;
        }
        _ => {}
    }
    Ok(())
}
