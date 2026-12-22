//! The system calls through `rustix`, with the feature `rustix`: no C function is called.

use std::io;
use std::os::unix::io::IntoRawFd;

use libc::{c_int, c_uint, c_void, off_t};
use rustix::fd::BorrowedFd;
use rustix::io::Errno;
use rustix::io_uring as ring;
use rustix::mm;

use super::{
    io_uring_getevents_arg, io_uring_params, IORING_ENTER_EXT_ARG, IORING_ENTER_EXT_ARG_REG,
};

// The kernel's structures as this crate and as rustix declare them have one layout.
const _: () = assert!(
    std::mem::size_of::<io_uring_params>() == std::mem::size_of::<ring::io_uring_params>()
        && std::mem::align_of::<io_uring_params>() == std::mem::align_of::<ring::io_uring_params>()
        && std::mem::size_of::<io_uring_getevents_arg>()
            == std::mem::size_of::<ring::io_uring_getevents_arg>()
);

/// # Safety
///
/// `fd` is an open ring, or with `IORING_REGISTER_USE_REGISTERED_RING` in `opcode` the index of a
/// registered one; `arg` points to what `opcode` reads and writes.
pub unsafe fn io_uring_register(
    fd: c_int,
    opcode: c_uint,
    arg: *const c_void,
    nr_args: c_uint,
) -> io::Result<c_int> {
    if fd < 0 {
        return Err(Errno::BADF.into());
    }
    // rustix's `IoringRegisterOp` does not name every operation this crate does. The call takes
    // `op | flags`, the operation 0 is `RegisterBuffers`, and the flags keep every bit: the
    // whole word goes in as flags.
    let done = ring::io_uring_register_with(
        BorrowedFd::borrow_raw(fd),
        ring::IoringRegisterOp::RegisterBuffers,
        ring::IoringRegisterFlags::from_bits_retain(opcode),
        arg,
        nr_args,
    )?;
    Ok(done as c_int)
}

/// # Safety
///
/// `p` points to the parameters of the ring to make.
pub unsafe fn io_uring_setup(entries: c_uint, p: *mut io_uring_params) -> io::Result<c_int> {
    let fd = ring::io_uring_setup(entries, &mut *p.cast::<ring::io_uring_params>())?;
    Ok(fd.into_raw_fd())
}

/// `arg` is read as the kernel reads it: an `io_uring_getevents_arg` with `IORING_ENTER_EXT_ARG`
/// in `flags`, else a signal set of the kernel's size (8 bytes); any other `size` is `EINVAL`,
/// which is the kernel's answer too. `IORING_ENTER_EXT_ARG_REG` is `EINVAL`: rustix has no such
/// call yet, and no method of this crate makes one.
///
/// # Safety
///
/// `fd` is an open ring, or with `IORING_ENTER_REGISTERED_RING` in `flags` the index of a
/// registered one; `arg` is null or points to `size` bytes.
pub unsafe fn io_uring_enter(
    fd: c_int,
    to_submit: c_uint,
    min_complete: c_uint,
    flags: c_uint,
    arg: *const c_void,
    size: usize,
) -> io::Result<c_int> {
    if fd < 0 {
        return Err(Errno::BADF.into());
    }
    if flags & IORING_ENTER_EXT_ARG_REG != 0 {
        return Err(Errno::INVAL.into());
    }
    let fd = BorrowedFd::borrow_raw(fd);
    let bits = ring::IoringEnterFlags::from_bits_retain(flags);
    let done = if flags & IORING_ENTER_EXT_ARG != 0 {
        if size != std::mem::size_of::<ring::io_uring_getevents_arg>() {
            return Err(Errno::INVAL.into());
        }
        let arg = arg.cast::<ring::io_uring_getevents_arg>().as_ref();
        ring::io_uring_enter_arg(fd, to_submit, min_complete, bits, arg)?
    } else if arg.is_null() {
        ring::io_uring_enter(fd, to_submit, min_complete, bits)?
    } else {
        if size != std::mem::size_of::<ring::KernelSigSet>() {
            return Err(Errno::INVAL.into());
        }
        let set = arg.cast::<ring::KernelSigSet>().as_ref();
        ring::io_uring_enter_sigmask(fd, to_submit, min_complete, bits, set)?
    };
    Ok(done as c_int)
}

/// # Safety
///
/// `fd` is open.
pub(crate) unsafe fn mmap(fd: c_int, offset: off_t, len: usize) -> io::Result<*mut c_void> {
    let offset = u64::try_from(offset).map_err(|_| Errno::INVAL)?;
    Ok(mm::mmap(
        std::ptr::null_mut(),
        len,
        mm::ProtFlags::READ | mm::ProtFlags::WRITE,
        mm::MapFlags::SHARED | mm::MapFlags::POPULATE,
        BorrowedFd::borrow_raw(fd),
        offset,
    )?)
}

/// # Safety
///
/// `addr` and `len` are a mapping made by [`mmap`].
pub(crate) unsafe fn madvise_dontfork(addr: *mut c_void, len: usize) -> io::Result<()> {
    Ok(mm::madvise(addr, len, mm::Advice::LinuxDontFork)?)
}

/// # Safety
///
/// `addr` and `len` are a mapping made by [`mmap`], not used after this.
pub(crate) unsafe fn munmap(addr: *mut c_void, len: usize) {
    let _ = mm::munmap(addr, len);
}
