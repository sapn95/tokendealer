//! Gives the Windows executable a version resource. Windows shows the product
//! name and version in the file's properties, and the code signing service
//! signs only a file whose resource names this product and the version being
//! released (docs/code-signing.md).

fn main() {
    let windows_target = std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows");
    // The resource compiler comes with the Windows SDK, so only a Windows host
    // has one. A build for Windows on macOS or Linux, such as clippy run for a
    // Windows target, leaves the resource out; releases are built on Windows.
    if !windows_target || !cfg!(windows) {
        return;
    }
    let version = env!("CARGO_PKG_VERSION");
    let mut resource = winresource::WindowsResource::new();
    resource
        .set("ProductName", "tokendealer")
        .set("FileDescription", "tokendealer")
        .set("ProductVersion", version)
        .set("FileVersion", version)
        .set("OriginalFilename", "tokendealer.exe")
        .set("LegalCopyright", "MIT licence, see LICENSE");
    if let Err(error) = resource.compile() {
        eprintln!("could not compile the Windows version resource: {error}");
        std::process::exit(1);
    }
}
