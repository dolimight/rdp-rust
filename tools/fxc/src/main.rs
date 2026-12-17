//! Stands in for the Windows SDK's `fxc.exe` in GPUI's build script.
//!
//! It accepts only the arguments that script passes and compiles with `d3dcompiler_47.dll`, which is
//! part of Windows and holds the same compiler.

use std::process::ExitCode;

use windows::Win32::Graphics::Direct3D::Fxc::{
    D3DCOMPILE_DEBUG, D3DCOMPILE_OPTIMIZATION_LEVEL3, D3DCOMPILE_SKIP_OPTIMIZATION, D3DCompile,
};
use windows::Win32::Graphics::Direct3D::ID3DBlob;
use windows::core::PCSTR;

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let (mut profile, mut entry, mut output, mut source, mut flags) = (None, None, None, None, 0);
    let mut arguments = std::env::args().skip(1);
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "/nologo" => {}
            "/T" => profile = arguments.next(),
            "/E" => entry = arguments.next(),
            "/Fo" => output = arguments.next(),
            "/Od" => flags |= D3DCOMPILE_SKIP_OPTIMIZATION,
            "/Zi" => flags |= D3DCOMPILE_DEBUG,
            "/O3" => flags |= D3DCOMPILE_OPTIMIZATION_LEVEL3,
            option if option.starts_with('/') => return Err(format!("unsupported option {option}")),
            _ => source = Some(argument),
        }
    }
    let missing = |name| format!("{name} is missing");
    let profile = profile.ok_or_else(|| missing("/T"))? + "\0";
    let entry = entry.ok_or_else(|| missing("/E"))? + "\0";
    let output = output.ok_or_else(|| missing("/Fo"))?;
    let source = source.ok_or_else(|| missing("the source file"))?;
    let text = std::fs::read(&source).map_err(|error| format!("{source}: {error}"))?;
    let name = source + "\0";

    let (mut code, mut messages) = (None, None);
    // SAFETY: the strings end with a zero and outlive the call, like the source and the results.
    let result = unsafe {
        D3DCompile(
            text.as_ptr().cast(),
            text.len(),
            PCSTR(name.as_ptr()),
            None,
            None,
            PCSTR(entry.as_ptr()),
            PCSTR(profile.as_ptr()),
            flags,
            0,
            &mut code,
            Some(&mut messages),
        )
    };
    if let Err(error) = result {
        let messages = messages.as_ref().map(|blob| String::from_utf8_lossy(bytes(blob)).into_owned());
        return Err(messages.unwrap_or_else(|| error.to_string()));
    }
    let code = code.ok_or("the compiler returned nothing")?;
    std::fs::write(&output, bytes(&code)).map_err(|error| format!("{output}: {error}"))
}

fn bytes(blob: &ID3DBlob) -> &[u8] {
    // SAFETY: the blob owns this memory and never changes it.
    unsafe { std::slice::from_raw_parts(blob.GetBufferPointer().cast(), blob.GetBufferSize()) }
}
