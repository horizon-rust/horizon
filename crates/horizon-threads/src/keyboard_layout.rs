//! Query the active OS keyboard layout for letter and symbol keys, matching
//! vanilla's `InputConstants.Type.KEYBOARD` (`SDL_GetKeyFromScancode` +
//! `SDL_GetKeyName`), so non-QWERTY layouts (such as AZERTY) show their real
//! key labels before any key has been pressed.

/// Every letter and symbol key whose display label follows the OS keyboard
/// layout: `(minecraft_key_name, pc_scancode_or_evdev, macos_vk)`.
///
/// The second column is both the Windows PS/2 Set 1 scancode and the Linux
/// evdev keycode (XKB/X11 keycode = `evdev + 8`). The third column is the
/// macOS Carbon `kVK_ANSI_*` virtual keycode.
#[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux", test))]
const LAYOUT_KEYS: &[(&str, u32, u16)] = &[
    ("key.keyboard.a", 0x1E, 0x00),
    ("key.keyboard.b", 0x30, 0x0B),
    ("key.keyboard.c", 0x2E, 0x08),
    ("key.keyboard.d", 0x20, 0x02),
    ("key.keyboard.e", 0x12, 0x0E),
    ("key.keyboard.f", 0x21, 0x03),
    ("key.keyboard.g", 0x22, 0x05),
    ("key.keyboard.h", 0x23, 0x04),
    ("key.keyboard.i", 0x17, 0x22),
    ("key.keyboard.j", 0x24, 0x26),
    ("key.keyboard.k", 0x25, 0x28),
    ("key.keyboard.l", 0x26, 0x25),
    ("key.keyboard.m", 0x32, 0x2E),
    ("key.keyboard.n", 0x31, 0x2D),
    ("key.keyboard.o", 0x18, 0x1F),
    ("key.keyboard.p", 0x19, 0x23),
    ("key.keyboard.q", 0x10, 0x0C),
    ("key.keyboard.r", 0x13, 0x0F),
    ("key.keyboard.s", 0x1F, 0x01),
    ("key.keyboard.t", 0x14, 0x11),
    ("key.keyboard.u", 0x16, 0x20),
    ("key.keyboard.v", 0x2F, 0x09),
    ("key.keyboard.w", 0x11, 0x0D),
    ("key.keyboard.x", 0x2D, 0x07),
    ("key.keyboard.y", 0x15, 0x10),
    ("key.keyboard.z", 0x2C, 0x06),
    ("key.keyboard.minus", 0x0C, 0x1B),
    ("key.keyboard.equal", 0x0D, 0x18),
    ("key.keyboard.left.bracket", 0x1A, 0x21),
    ("key.keyboard.right.bracket", 0x1B, 0x1E),
    ("key.keyboard.backslash", 0x2B, 0x2A),
    ("key.keyboard.semicolon", 0x27, 0x29),
    ("key.keyboard.apostrophe", 0x28, 0x27),
    ("key.keyboard.grave.accent", 0x29, 0x32),
    ("key.keyboard.comma", 0x33, 0x2B),
    ("key.keyboard.period", 0x34, 0x2F),
    ("key.keyboard.slash", 0x35, 0x2C),
];

/// Query the active OS keyboard layout and return `(key_name, unshifted_text)`
/// pairs for every letter/symbol key that resolves to a character.
///
/// Call on the main UI / event-loop thread: macOS Carbon's
/// `TISCopyCurrentKeyboardLayoutInputSource` requires the main thread, and
/// Windows' `GetKeyboardLayout(0)` reads the calling thread's active layout.
///
/// Returns `None` if the platform cannot be queried (e.g., headless Linux
/// without an X11 display or `XKB_DEFAULT_LAYOUT`, or mobile targets), in
/// which case callers should keep any labels already learned from key events.
pub fn probe_keyboard_layout() -> Option<Vec<(&'static str, String)>> {
    #[cfg(target_os = "windows")]
    {
        windows::probe()
    }
    #[cfg(target_os = "macos")]
    {
        macos::probe()
    }
    #[cfg(target_os = "linux")]
    {
        linux::probe()
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        None
    }
}

#[cfg(target_os = "windows")]
mod windows {
    use super::LAYOUT_KEYS;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetKeyboardLayout, MAPVK_VK_TO_CHAR, MAPVK_VSC_TO_VK_EX, MapVirtualKeyExW, ToUnicodeEx,
    };

    /// `ToUnicodeEx` flag (Windows 10 1607+): do not change keyboard state
    /// (preserves any pending dead-key state).
    const TO_UNICODE_NO_STATE_CHANGE: u32 = 1 << 2;

    pub(super) fn probe() -> Option<Vec<(&'static str, String)>> {
        // SAFETY: `GetKeyboardLayout(0)` queries the calling thread's active
        // keyboard layout handle; `MapVirtualKeyExW` and `ToUnicodeEx` with
        // `TO_UNICODE_NO_STATE_CHANGE` are stateless lookups.
        let hkl = unsafe { GetKeyboardLayout(0) };
        let empty_state = [0u8; 256];
        let mut out = Vec::with_capacity(LAYOUT_KEYS.len());
        for &(name, scancode, _) in LAYOUT_KEYS {
            let vk = unsafe { MapVirtualKeyExW(scancode, MAPVK_VSC_TO_VK_EX, hkl) };
            if vk == 0 {
                continue;
            }
            let mut buf = [0u16; 4];
            let count = unsafe {
                ToUnicodeEx(
                    vk,
                    scancode,
                    empty_state.as_ptr(),
                    buf.as_mut_ptr(),
                    buf.len() as i32,
                    TO_UNICODE_NO_STATE_CHANGE,
                    hkl,
                )
            };
            if count > 0
                && (count as usize) <= buf.len()
                && let Ok(text) = String::from_utf16(&buf[..count as usize])
            {
                out.push((name, text));
                continue;
            }
            if count == -1
                && buf[0] != 0
                && let Some(c) = char::from_u32(u32::from(buf[0]))
            {
                out.push((name, c.to_string()));
                continue;
            }
            // Fallback for layouts/keys where `ToUnicodeEx` returns 0:
            // low 16 bits hold the unshifted UTF-16 code unit; bit 31 flags a
            // dead key without mutating keyboard state.
            let raw = unsafe { MapVirtualKeyExW(vk, MAPVK_VK_TO_CHAR, hkl) };
            let code_unit = raw & 0xFFFF;
            if code_unit != 0
                && let Some(c) = char::from_u32(code_unit)
            {
                out.push((name, c.to_string()));
            }
        }
        (!out.is_empty()).then_some(out)
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use super::LAYOUT_KEYS;
    use std::ffi::c_void;

    const K_UC_KEY_ACTION_DISPLAY: u16 = 3;
    const K_UC_KEY_TRANSLATE_NO_DEAD_KEYS_MASK: u32 = 1 << 0;

    #[link(name = "Carbon", kind = "framework")]
    unsafe extern "C" {
        static kTISPropertyUnicodeKeyLayoutData: *const c_void;
        fn TISCopyCurrentKeyboardLayoutInputSource() -> *mut c_void;
        fn TISGetInputSourceProperty(source: *mut c_void, key: *const c_void) -> *const c_void;
        fn LMGetKbdType() -> u8;
        fn UCKeyTranslate(
            key_layout_ptr: *const u8,
            virtual_key_code: u16,
            key_action: u16,
            modifier_key_state: u32,
            keyboard_type: u32,
            key_translate_options: u32,
            dead_key_state: *mut u32,
            max_string_length: usize,
            actual_string_length: *mut usize,
            unicode_string: *mut u16,
        ) -> i32;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFDataGetBytePtr(data: *const c_void) -> *const u8;
        fn CFRelease(cf: *const c_void);
    }

    pub(super) fn probe() -> Option<Vec<(&'static str, String)>> {
        // SAFETY: Carbon TIS / CoreFoundation calls with null checks and
        // balanced `CFRelease` on the owned input source.
        unsafe {
            let source = TISCopyCurrentKeyboardLayoutInputSource();
            if source.is_null() {
                return None;
            }
            let data = TISGetInputSourceProperty(source, kTISPropertyUnicodeKeyLayoutData);
            let layout_ptr = if data.is_null() {
                std::ptr::null()
            } else {
                CFDataGetBytePtr(data)
            };
            if layout_ptr.is_null() {
                CFRelease(source);
                return None;
            }
            let kbd_type = u32::from(LMGetKbdType());
            let mut out = Vec::with_capacity(LAYOUT_KEYS.len());
            for &(name, _, mac_vk) in LAYOUT_KEYS {
                let mut dead_key_state = 0u32;
                let mut actual_len = 0usize;
                let mut buf = [0u16; 4];
                let status = UCKeyTranslate(
                    layout_ptr,
                    mac_vk,
                    K_UC_KEY_ACTION_DISPLAY,
                    0,
                    kbd_type,
                    K_UC_KEY_TRANSLATE_NO_DEAD_KEYS_MASK,
                    &mut dead_key_state,
                    buf.len(),
                    &mut actual_len,
                    buf.as_mut_ptr(),
                );
                if status == 0
                    && actual_len > 0
                    && actual_len <= buf.len()
                    && let Ok(text) = String::from_utf16(&buf[..actual_len])
                {
                    out.push((name, text));
                }
            }
            CFRelease(source);
            (!out.is_empty()).then_some(out)
        }
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::LAYOUT_KEYS;
    use std::ffi::{CStr, c_char, c_int, c_uchar, c_uint, c_ulong, c_void};
    use std::ptr;

    /// Convert an X11/XKB keysym to a displayable Unicode character, including
    /// dead-key diacritics (e.g. `XK_dead_circumflex` -> `^` on AZERTY).
    pub(super) fn keysym_to_char(
        sym: u32,
        xkb_to_utf32: Option<unsafe extern "C" fn(u32) -> u32>,
    ) -> Option<char> {
        if sym == 0 {
            return None;
        }
        // Dead keys (`XK_dead_*`) map to their visible spacing mark, matching
        // `winit`'s `Key::Dead(Some(c))` handling in `keybinds::learn_layout`.
        let dead = match sym {
            0xFE50 => Some('`'),
            0xFE51 => Some('\u{00B4}'),
            0xFE52 => Some('^'),
            0xFE53 => Some('~'),
            0xFE57 => Some('\u{00A8}'),
            0xFE58 => Some('\u{00B0}'),
            0xFE5A => Some('\u{02C7}'),
            0xFE5B => Some('\u{00B8}'),
            _ => None,
        };
        if dead.is_some() {
            return dead;
        }
        if let Some(to_utf32) = xkb_to_utf32 {
            // SAFETY: `xkb_keysym_to_utf32` is a pure lookup function.
            let cp = unsafe { to_utf32(sym) };
            if cp != 0 {
                return char::from_u32(cp);
            }
        }
        match sym {
            0x0020..=0x007E | 0x00A0..=0x00FF => char::from_u32(sym),
            0x0100_0000..=0x0110_FFFF => char::from_u32(sym - 0x0100_0000),
            _ => None,
        }
    }

    struct Lib(*mut c_void);

    impl Lib {
        fn open(name: &CStr) -> Option<Self> {
            // SAFETY: `dlopen` with a valid NUL-terminated library name.
            let handle = unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_LAZY | libc::RTLD_LOCAL) };
            (!handle.is_null()).then_some(Self(handle))
        }

        unsafe fn sym(&self, name: &CStr) -> *mut c_void {
            unsafe { libc::dlsym(self.0, name.as_ptr()) }
        }
    }

    impl Drop for Lib {
        fn drop(&mut self) {
            // SAFETY: `self.0` came from a successful `dlopen`.
            unsafe {
                libc::dlclose(self.0);
            }
        }
    }

    #[repr(C)]
    #[derive(Default)]
    struct XkbStateRec {
        group: c_uchar,
        locked_group: c_uchar,
        base_group: u16,
        latched_group: u16,
        mods: c_uchar,
        base_mods: c_uchar,
        latched_mods: c_uchar,
        locked_mods: c_uchar,
        compat_state: c_uchar,
        grab_mods: c_uchar,
        compat_grab_mods: c_uchar,
        lookup_mods: c_uchar,
        compat_lookup_mods: c_uchar,
        ptr_buttons: u16,
    }

    #[cfg(test)]
    #[repr(C)]
    struct XkbRuleNames {
        rules: *const c_char,
        model: *const c_char,
        layout: *const c_char,
        variant: *const c_char,
        options: *const c_char,
    }

    const XKB_USE_CORE_KBD: c_uint = 0x0100;

    fn probe_x11() -> Option<Vec<(&'static str, String)>> {
        if std::env::var_os("DISPLAY").is_none_or(|v| v.is_empty()) {
            return None;
        }
        let x11 = Lib::open(c"libX11.so.6")?;
        let xkb_lib = Lib::open(c"libxkbcommon.so.0");
        // SAFETY: Resolving standard libX11 / libxkbcommon symbols by their C
        // ABI signatures; null checks guard every pointer before calling.
        unsafe {
            let open_display = x11.sym(c"XOpenDisplay");
            let close_display = x11.sym(c"XCloseDisplay");
            let keycode_to_keysym = x11.sym(c"XkbKeycodeToKeysym");
            if open_display.is_null() || close_display.is_null() || keycode_to_keysym.is_null() {
                return None;
            }
            let open_display: unsafe extern "C" fn(*const c_char) -> *mut c_void =
                std::mem::transmute(open_display);
            let close_display: unsafe extern "C" fn(*mut c_void) -> c_int =
                std::mem::transmute(close_display);
            let keycode_to_keysym: unsafe extern "C" fn(
                *mut c_void,
                c_uchar,
                c_int,
                c_int,
            ) -> c_ulong = std::mem::transmute(keycode_to_keysym);

            let get_state_ptr = x11.sym(c"XkbGetState");
            let xkb_to_utf32: Option<unsafe extern "C" fn(u32) -> u32> = xkb_lib
                .as_ref()
                .map(|l| l.sym(c"xkb_keysym_to_utf32"))
                .filter(|p| !p.is_null())
                .map(|p| std::mem::transmute(p));

            let dpy = open_display(ptr::null());
            if dpy.is_null() {
                return None;
            }
            let mut group = 0i32;
            if !get_state_ptr.is_null() {
                let get_state: unsafe extern "C" fn(
                    *mut c_void,
                    c_uint,
                    *mut XkbStateRec,
                ) -> c_int = std::mem::transmute(get_state_ptr);
                let mut state = XkbStateRec::default();
                if get_state(dpy, XKB_USE_CORE_KBD, &mut state) == 0 {
                    group = i32::from(state.group);
                }
            }
            let mut out = Vec::with_capacity(LAYOUT_KEYS.len());
            for &(name, evdev, _) in LAYOUT_KEYS {
                let kc = (evdev + 8) as c_uchar;
                let sym = keycode_to_keysym(dpy, kc, group, 0) as u32;
                if let Some(c) = keysym_to_char(sym, xkb_to_utf32) {
                    out.push((name, c.to_string()));
                }
            }
            close_display(dpy);
            (!out.is_empty()).then_some(out)
        }
    }

    #[cfg(test)]
    pub(super) fn probe_xkb_names(
        layout: Option<&str>,
        variant: Option<&str>,
    ) -> Option<Vec<(&'static str, String)>> {
        use std::ffi::CString;
        let xkb = Lib::open(c"libxkbcommon.so.0")?;
        let layout_c = layout.and_then(|s| CString::new(s).ok());
        let variant_c = variant.and_then(|s| CString::new(s).ok());
        // SAFETY: Standard libxkbcommon C ABI calls with null checks and
        // balanced unref calls for every created object.
        unsafe {
            let ctx_new = xkb.sym(c"xkb_context_new");
            let ctx_unref = xkb.sym(c"xkb_context_unref");
            let map_new = xkb.sym(c"xkb_keymap_new_from_names");
            let map_unref = xkb.sym(c"xkb_keymap_unref");
            let state_new = xkb.sym(c"xkb_state_new");
            let state_unref = xkb.sym(c"xkb_state_unref");
            let get_sym = xkb.sym(c"xkb_state_key_get_one_sym");
            let to_utf32_ptr = xkb.sym(c"xkb_keysym_to_utf32");
            if ctx_new.is_null()
                || ctx_unref.is_null()
                || map_new.is_null()
                || map_unref.is_null()
                || state_new.is_null()
                || state_unref.is_null()
                || get_sym.is_null()
            {
                return None;
            }
            let ctx_new: unsafe extern "C" fn(c_int) -> *mut c_void = std::mem::transmute(ctx_new);
            let ctx_unref: unsafe extern "C" fn(*mut c_void) = std::mem::transmute(ctx_unref);
            let map_new: unsafe extern "C" fn(
                *mut c_void,
                *const XkbRuleNames,
                c_int,
            ) -> *mut c_void = std::mem::transmute(map_new);
            let map_unref: unsafe extern "C" fn(*mut c_void) = std::mem::transmute(map_unref);
            let state_new: unsafe extern "C" fn(*mut c_void) -> *mut c_void =
                std::mem::transmute(state_new);
            let state_unref: unsafe extern "C" fn(*mut c_void) = std::mem::transmute(state_unref);
            let get_sym: unsafe extern "C" fn(*mut c_void, u32) -> u32 =
                std::mem::transmute(get_sym);
            let to_utf32: Option<unsafe extern "C" fn(u32) -> u32> =
                (!to_utf32_ptr.is_null()).then(|| std::mem::transmute(to_utf32_ptr));

            let ctx = ctx_new(0);
            if ctx.is_null() {
                return None;
            }
            let names = XkbRuleNames {
                rules: ptr::null(),
                model: ptr::null(),
                layout: layout_c.as_ref().map_or(ptr::null(), |s| s.as_ptr()),
                variant: variant_c.as_ref().map_or(ptr::null(), |s| s.as_ptr()),
                options: ptr::null(),
            };
            let keymap = map_new(ctx, &names, 0);
            if keymap.is_null() {
                ctx_unref(ctx);
                return None;
            }
            let state = state_new(keymap);
            if state.is_null() {
                map_unref(keymap);
                ctx_unref(ctx);
                return None;
            }
            let mut out = Vec::with_capacity(LAYOUT_KEYS.len());
            for &(name, evdev, _) in LAYOUT_KEYS {
                let sym = get_sym(state, evdev + 8);
                if let Some(c) = keysym_to_char(sym, to_utf32) {
                    out.push((name, c.to_string()));
                }
            }
            state_unref(state);
            map_unref(keymap);
            ctx_unref(ctx);
            (!out.is_empty()).then_some(out)
        }
    }

    pub(super) fn probe() -> Option<Vec<(&'static str, String)>> {
        // Query the live X11 / XWayland server keymap when available. On pure
        // Wayland without X11, return `None` rather than reading static
        // `XKB_DEFAULT_LAYOUT` env config (which can be stale and overwrite
        // keypress-learned labels on focus regain).
        probe_x11()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_key_table_covers_all_26_letters_and_11_symbols() {
        assert_eq!(LAYOUT_KEYS.len(), 37);
        let mut names: Vec<&str> = LAYOUT_KEYS.iter().map(|(n, _, _)| *n).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), 37);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_xkb_probe_maps_azerty_and_qwerty_keys() {
        // Requires libxkbcommon.so.0 + xkeyboard-config; skip cleanly if absent.
        let Some(fr) = linux::probe_xkb_names(Some("fr"), None) else {
            return;
        };
        fn get<'a>(entries: &'a [(&str, String)], key: &str) -> Option<&'a str> {
            entries
                .iter()
                .find(|(k, _)| *k == key)
                .map(|(_, v)| v.as_str())
        }
        assert_eq!(get(&fr, "key.keyboard.w"), Some("z"));
        assert_eq!(get(&fr, "key.keyboard.a"), Some("q"));
        assert_eq!(get(&fr, "key.keyboard.s"), Some("s"));
        assert_eq!(get(&fr, "key.keyboard.d"), Some("d"));
        assert_eq!(get(&fr, "key.keyboard.q"), Some("a"));
        assert_eq!(get(&fr, "key.keyboard.semicolon"), Some("m"));
        assert_eq!(get(&fr, "key.keyboard.m"), Some(","));
        assert_eq!(get(&fr, "key.keyboard.left.bracket"), Some("^"));

        let us = linux::probe_xkb_names(Some("us"), None).expect("us xkb keymap");
        assert_eq!(get(&us, "key.keyboard.w"), Some("w"));
        assert_eq!(get(&us, "key.keyboard.a"), Some("a"));
        assert_eq!(get(&us, "key.keyboard.q"), Some("q"));
    }
}
