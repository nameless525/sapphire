//! D14 offline gate control. No arguments run only deterministic checks.
#![forbid(unsafe_code)]
mod bench;
mod demo;
mod envelope;
mod explain;
mod motion;
mod plan;
mod strips;
mod sweep;
mod wire;

fn main() -> Result<(), &'static str> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    match &args[..] {
        [] => {
            demo::control();
            Ok(())
        }
        [mode] if mode == "--bench" => {
            bench::benchmark();
            Ok(())
        }
        [mode]
            if matches!(
                mode.as_str(),
                "--oracle" | "--trace" | "--sample" | "--explain"
            ) =>
        {
            wire::run(mode)
        }
        _ => Err("expected no arguments, --oracle, --trace, --sample, --explain or --bench"),
    }
}

#[cfg(test)]
mod tests;
