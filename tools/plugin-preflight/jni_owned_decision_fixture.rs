//! Test-only Rust driver for a statically linked, repository-owned C JNI probe.
//! It neither links JVM at build time nor loads any extension class or JAR.
use std::{
    ffi::CString,
    os::{raw::c_char, unix::ffi::OsStrExt},
    process::ExitCode,
    ptr,
};

#[derive(Clone, Copy, Eq, PartialEq)]
enum Decision {
    Allow,
    Cancel,
    JavaException,
    InvalidValue,
    InvalidStatus,
}

fn decode(status: i32, value: i32) -> Decision {
    match (status, value) {
        (0, 0) => Decision::Allow,
        (0, 1) => Decision::Cancel,
        (0, _) => Decision::InvalidValue,
        (1, _) => Decision::JavaException,
        _ => Decision::InvalidStatus,
    }
}

#[unsafe(no_mangle)]
extern "C" fn morecore_fixture_classify_decision(status: i32, value: i32) -> i32 {
    match decode(status, value) {
        Decision::Allow => 0,
        Decision::Cancel => 1,
        Decision::JavaException => 2,
        Decision::InvalidValue => 3,
        Decision::InvalidStatus => 4,
    }
}

unsafe extern "C" {
    fn morecore_owned_probe_main(argc: i32, argv: *mut *mut c_char) -> i32;
}

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    let Some(libjvm) = args.next() else {
        return ExitCode::FAILURE;
    };
    if args.next().is_some() || !std::path::Path::new(&libjvm).is_absolute() {
        return ExitCode::FAILURE;
    }
    let Ok(libjvm) = CString::new(libjvm.as_bytes()) else {
        return ExitCode::FAILURE;
    };
    // Match the fixed Linux C fixture's argv contract. Supply mutable,
    // NUL-terminated bytes and a NULL sentinel; C retains no pointers.
    let mut argv0 = b"owned-rust-jni\0".to_vec();
    let mut path = libjvm.into_bytes_with_nul();
    let mut mode = b"--fixture\0".to_vec();
    let mut argv = [
        argv0.as_mut_ptr().cast(),
        path.as_mut_ptr().cast(),
        mode.as_mut_ptr().cast(),
        ptr::null_mut(),
    ];
    // SAFETY: all three backing buffers outlive this call, argv[3] is NULL,
    // the offline C probe accepts this exact argv shape and does not unwind.
    if unsafe { morecore_owned_probe_main(3, argv.as_mut_ptr()) } == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
