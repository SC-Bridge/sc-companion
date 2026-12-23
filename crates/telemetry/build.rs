// Compiles the game's telemetry protos with protox (pure Rust), so building
// needs no protoc install. The protos live at the repository root, shared
// with the Go build.
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let fds = protox::compile(["sc/game/telemetry/v1/api.proto"], ["../../protos"])?;
    // The server half is only used by tests, to stand in for the game.
    tonic_prost_build::configure().compile_fds(fds)?;
    println!("cargo:rerun-if-changed=../../protos");
    Ok(())
}
