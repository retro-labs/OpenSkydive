// SPDX-License-Identifier: GPL-3.0-only

//! COM apartment setup for every thread that calls UI Automation or WinRT.

use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};

struct Apartment {
    /// Whether this thread owes a `CoUninitialize`.
    entered: bool,
}

impl Drop for Apartment {
    fn drop(&mut self) {
        if self.entered {
            // SAFETY: balances the successful `CoInitializeEx` of this same thread.
            unsafe { CoUninitialize() };
        }
    }
}

thread_local! {
    static APARTMENT: Apartment = enter();
}

fn enter() -> Apartment {
    // SAFETY: no reserved pointer is passed; initialization is per calling thread.
    let result = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    // RPC_E_CHANGED_MODE means the host already runs another apartment model on this thread.
    // COM and WinRT work in it as well, so only a success is paired with an uninitialize.
    Apartment {
        entered: result.is_ok(),
    }
}

/// Makes the calling thread usable for COM. Cheap after the first call on a thread.
pub fn init() {
    APARTMENT.with(|_| {});
}
