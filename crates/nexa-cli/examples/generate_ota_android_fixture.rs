use std::path::Path;

fn main() {
    let mut args = std::env::args().skip(1);
    let input = args
        .next()
        .expect("usage: generate_ota_android_fixture <app.nx> <output> <name>");
    let output = args
        .next()
        .expect("usage: generate_ota_android_fixture <app.nx> <output> <name>");
    let name = args
        .next()
        .expect("usage: generate_ota_android_fixture <app.nx> <output> <name>");
    if args.next().is_some() {
        panic!("usage: generate_ota_android_fixture <app.nx> <output> <name>");
    }
    nexa_cli::generate_ota_project(Path::new(&input), "android", Path::new(&output), &name)
        .unwrap_or_else(|error| panic!("failed to generate Android OTA host: {error}"));
}
