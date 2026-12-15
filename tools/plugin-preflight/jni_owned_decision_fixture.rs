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

#[unsafe(no_mangle)]
extern "C" fn morecore_fixture_placement_scope(
    x: i32,
    y: i32,
    z: i32,
    dimension: i32,
    chunk_x: i32,
    chunk_z: i32,
) -> i32 {
    let slice = match dimension {
        0 => -64..320,
        1 | 2 => 0..256,
        _ => return 1,
    };
    if !slice.contains(&y) {
        return 2;
    }
    let allowed = -29_999_999..=29_999_999;
    if !allowed.contains(&x) || !allowed.contains(&z) {
        return 4;
    }
    if (x.div_euclid(16), z.div_euclid(16)) == (chunk_x, chunk_z) {
        0
    } else {
        3
    }
}

#[allow(dead_code)] // Fixture uses the raw ABI; the server owns the scoped API.
#[path = "../../crates/morecore-server/src/plugin_host_scope.rs"]
mod plugin_host_scope;
use plugin_host_scope::HostScope;
struct ForeignScope {
    scope: HostScope,
    thread: Option<std::thread::ThreadId>,
}

static FOREIGN_SCOPE: std::sync::Mutex<ForeignScope> = std::sync::Mutex::new(ForeignScope {
    scope: HostScope::new(),
    thread: None,
});

// JNI/FFM carries actors as signed Java int, but identity is the full bit pattern.
fn actor_bits(owner: i32) -> u32 {
    u32::from_ne_bytes(owner.to_ne_bytes())
}

#[unsafe(no_mangle)]
extern "C" fn morecore_fixture_foreign_begin(owner: i32) -> i64 {
    FOREIGN_SCOPE
        .lock()
        .ok()
        .and_then(|mut frame| {
            let token = frame.scope.begin(actor_bits(owner))?;
            frame.thread = Some(std::thread::current().id());
            Some(token)
        })
        .unwrap_or(0)
}

#[unsafe(no_mangle)]
extern "C" fn morecore_fixture_foreign_operation(owner: i32, token: i64, value: i32) -> i32 {
    if (0..=20).contains(&value)
        && FOREIGN_SCOPE
            .lock()
            .is_ok_and(|mut frame| {
                frame.thread == Some(std::thread::current().id())
                    && frame.scope.consume(actor_bits(owner), token)
            })
    {
        value * 3
    } else {
        -1
    }
}

#[unsafe(no_mangle)]
extern "C" fn morecore_fixture_foreign_end(owner: i32, token: i64) -> i32 {
    i32::from(
        FOREIGN_SCOPE
            .lock()
            .is_ok_and(|mut frame| {
                if frame.thread != Some(std::thread::current().id())
                    || !frame.scope.end(actor_bits(owner), token)
                {
                    return false;
                }
                frame.thread = None;
                true
            }),
    )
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
