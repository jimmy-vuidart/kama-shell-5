//! The log of the programs of the shell drawn with iced: `RUST_LOG` when
//! set, else warnings, plus the program's own messages from `info` up.

/// Installs the global `tracing` subscriber on stderr. `program` is the
/// crate's target name (`coquille_dock`); `ansi` colors the output (off for
/// the greeter and the polkit agent, whose stderr is a journal).
pub fn init(program: &str, ansi: bool) {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new(default_filter(program)));
    let builder = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr);
    // Left alone when colored, so `NO_COLOR` keeps working.
    if ansi {
        builder.init();
    } else {
        builder.with_ansi(false).init();
    }
}

/// Quiet GPU, SVG and layer-shell noise; the program itself from `info`.
fn default_filter(program: &str) -> String {
    format!("warn,wgpu_hal=error,usvg=error,svgtree=error,layershellev=error,{program}=info")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_filter_parses_and_names_the_program() {
        let filter = default_filter("coquille_dock");
        assert!(filter.ends_with(",coquille_dock=info"));
        assert!(tracing_subscriber::EnvFilter::try_new(&filter).is_ok());
    }
}
