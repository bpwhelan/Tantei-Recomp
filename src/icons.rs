use crate::{
    icon_pack::{self, RT_GROUP_ICON, RT_ICON},
    library::Game,
};
use anyhow::{Context, Result, anyhow, bail};
use eframe::egui;
use std::{ffi::c_void, os::windows::ffi::OsStrExt, path::Path};

pub const TANTEI_PNG: &[u8] = include_bytes!("../assets/icons/tantei.png");
pub const MISSING_HEIR_PNG: &[u8] = include_bytes!("../assets/icons/missing-heir.png");
pub const GIRL_WHO_STANDS_BEHIND_PNG: &[u8] =
    include_bytes!("../assets/icons/girl-who-stands-behind.png");
pub const EMIO_PNG: &[u8] = include_bytes!("../assets/icons/emio.png");

pub fn game_png(game: Game) -> &'static [u8] {
    match game {
        Game::MissingHeir => MISSING_HEIR_PNG,
        Game::GirlWhoStandsBehind => GIRL_WHO_STANDS_BEHIND_PNG,
        Game::Emio => EMIO_PNG,
    }
}

pub fn launcher_icon() -> Result<egui::IconData> {
    let img = icon_pack::decode_png(TANTEI_PNG).map_err(|e| anyhow!(e))?;
    let resized = icon_pack::resize_premul(&img, 256);
    Ok(egui::IconData {
        rgba: resized.into_raw(),
        width: 256,
        height: 256,
    })
}

pub fn ui_image(png: &[u8], size: u32) -> Result<egui::ColorImage> {
    let img = icon_pack::decode_png(png).map_err(|e| anyhow!(e))?;
    let resized = icon_pack::resize_premul(&img, size);
    Ok(egui::ColorImage::from_rgba_unmultiplied(
        [size as usize, size as usize],
        resized.as_raw(),
    ))
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn BeginUpdateResourceW(file_name: *const u16, delete_existing: i32) -> *mut c_void;
    fn UpdateResourceW(
        update: *mut c_void,
        res_type: *const u16,
        res_name: *const u16,
        lang: u16,
        data: *const c_void,
        cb: u32,
    ) -> i32;
    fn EndUpdateResourceW(update: *mut c_void, discard: i32) -> i32;
    fn LoadLibraryExW(path: *const u16, file: *mut c_void, flags: u32) -> *mut c_void;
    fn FindResourceW(module: *mut c_void, name: *const u16, res_type: *const u16) -> *mut c_void;
    fn FreeLibrary(module: *mut c_void) -> i32;
}

const LOAD_LIBRARY_AS_DATAFILE: u32 = 0x0000_0002;

fn make_int_resource(id: u16) -> *const u16 {
    id as usize as *const u16
}

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain(Some(0)).collect()
}

pub fn has_exe_icon(exe: &Path) -> bool {
    let path = wide(exe);
    unsafe {
        let module = LoadLibraryExW(
            path.as_ptr(),
            std::ptr::null_mut(),
            LOAD_LIBRARY_AS_DATAFILE,
        );
        if module.is_null() {
            return false;
        }
        let found = !FindResourceW(
            module,
            make_int_resource(1),
            make_int_resource(RT_GROUP_ICON),
        )
        .is_null();
        FreeLibrary(module);
        found
    }
}

pub fn embed_game_icon(exe: &Path, game: Game) -> Result<()> {
    let res = icon_pack::build_icon_resources(game_png(game)).map_err(|e| anyhow!(e))?;
    let path = wide(exe);
    unsafe {
        let handle = BeginUpdateResourceW(path.as_ptr(), 0);
        if handle.is_null() {
            return Err(std::io::Error::last_os_error())
                .with_context(|| format!("Opening {} for icon update", exe.display()));
        }
        for (id, payload) in &res.images {
            let ok = UpdateResourceW(
                handle,
                make_int_resource(RT_ICON),
                make_int_resource(*id),
                0,
                payload.as_ptr().cast(),
                payload.len() as u32,
            );
            if ok == 0 {
                let err = std::io::Error::last_os_error();
                EndUpdateResourceW(handle, 1);
                bail!("Updating icon image {id} in {}: {err}", exe.display());
            }
        }
        let ok = UpdateResourceW(
            handle,
            make_int_resource(RT_GROUP_ICON),
            make_int_resource(1),
            0,
            res.group_dir.as_ptr().cast(),
            res.group_dir.len() as u32,
        );
        if ok == 0 {
            let err = std::io::Error::last_os_error();
            EndUpdateResourceW(handle, 1);
            bail!("Updating icon group in {}: {err}", exe.display());
        }
        if EndUpdateResourceW(handle, 0) == 0 {
            return Err(std::io::Error::last_os_error())
                .with_context(|| format!("Committing icon resource to {}", exe.display()));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::GAMES;

    #[test]
    fn all_icons_are_real_transparent_pngs_and_encode_cleanly() {
        for (name, bytes) in [
            ("tantei", TANTEI_PNG),
            ("missing-heir", MISSING_HEIR_PNG),
            ("girl-who-stands-behind", GIRL_WHO_STANDS_BEHIND_PNG),
            ("emio", EMIO_PNG),
        ] {
            let img = icon_pack::decode_png(bytes).expect(name);
            assert_eq!(img.width(), img.height(), "{name} should be square");
            assert!(img.width() >= 256, "{name} should be high resolution");
            let transparent = img.pixels().filter(|p| p[3] == 0).count();
            let opaque = img.pixels().filter(|p| p[3] == 255).count();
            assert!(transparent > 0, "{name} must have real transparent pixels");
            assert!(opaque > 0, "{name} must have opaque icon pixels");
            let res = icon_pack::build_icon_resources(bytes).expect(name);
            assert_eq!(res.images.len(), icon_pack::ICON_SIZES.len());
            assert_eq!(res.group_dir.len(), 6 + icon_pack::ICON_SIZES.len() * 14);
            let win32_res = icon_pack::build_win32_res(&res);
            assert!(win32_res.len() > 1000 && win32_res.len().is_multiple_of(4));
        }
        for g in GAMES {
            assert!(!game_png(g).is_empty());
        }
        let icon = launcher_icon().unwrap();
        assert_eq!((icon.width, icon.height), (256, 256));
    }
}
