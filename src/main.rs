mod config;
mod device;
mod face;
mod service;
mod theme;
mod ui;
mod watch;

use config::Result;
fn run() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [] => ui::run(),
        [arg] if arg == "daemon" => service::run(),
        [arg] if arg == "doctor" => {
            let theme = theme::Theme::load();
            println!(
                "Theme     {} (accent #{:02x}{:02x}{:02x})",
                theme.name, theme.accent[0], theme.accent[1], theme.accent[2]
            );
            println!("Profile   {}", config::path().display());
            let config = config::load(&config::path())?;
            println!(
                "Pages     {}",
                config
                    .pages
                    .iter()
                    .map(|p| p.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            );
            println!("Service   {}", service::status());
            let path = device::discover()?;
            println!(
                "USB       Logitech MX Creative Keypad (046d:c354) at {}",
                path.display()
            );
            device::open(&path)?;
            println!("Access    Read/write available");
            Ok(())
        }
        [arg] if matches!(arg.as_str(), "--help" | "-h") => {
            println!(
                "mxpad          Edit keypad bindings\nmxpad daemon   Handle keypad buttons and LCD faces\nmxpad doctor   Check theme, profile, service and USB access"
            );
            Ok(())
        }
        _ => Err("Unknown command. Run mxpad --help.".into()),
    }
}
fn main() {
    if let Err(e) = run() {
        eprintln!("mxpad: {e}");
        std::process::exit(1);
    }
}
