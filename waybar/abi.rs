use gtk::{Container, ffi, glib::translate::from_glib_none};
use std::ffi::{c_char, c_void};

#[repr(C)]
pub struct InitInfo {
    object: *mut c_void,
    version: *const c_char,
    root: unsafe extern "C" fn(*mut c_void) -> *mut ffi::GtkContainer,
    queue_update: unsafe extern "C" fn(*mut c_void),
}

#[unsafe(no_mangle)]
pub static wbcffi_version: usize = 2;

pub unsafe fn root(info: *const InitInfo) -> Option<Container> {
    // Waybar calls the CFFI module from its already initialized GTK main thread.
    unsafe {
        let info = info.as_ref()?;
        gtk::set_initialized();
        from_glib_none((info.root)(info.object))
    }
}
