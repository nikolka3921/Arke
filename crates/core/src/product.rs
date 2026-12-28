// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! What this version of Arke is called, and the names Windows knows it by.
//!
//! Linza is a modified version of Arke, so it has a name and IDs of its own (TRADEMARK.md): its
//! folders, search service, folder handler, saved passwords and taskbar button are not Arke's, and
//! both can be installed on one PC. `installer/arke.iss` has the same values. On Linux it still
//! goes by Arke's names; no Linux build of it is published.

/// The name people see.
pub const NAME: &str = "Linza";
/// The installed program's file name without `.exe`. Cargo builds it as `arke.exe`; the installer
/// gives it this name.
pub const EXE_STEM: &str = "linza";
/// [`EXE_STEM`] with its extension.
pub const EXE: &str = "linza.exe";
/// The installed copy's AppUserModelID.
pub const APP_USER_MODEL_ID: &str = "nikolka3921.Linza";
/// The COM class folders are opened through, in registry form...
pub const CLSID: &str = "{E714439F-4D91-411B-B34B-D1988E203B2A}";
/// ...and as a number.
pub const CLSID_VALUE: u128 = 0xE714_439F_4D91_411B_B34B_D198_8E20_3B2A;
/// The installer's `AppId`, as Windows names its entry in the list of apps.
pub const SETUP_ID: &str = "{167394A0-0B6A-4B2D-B0FB-326698EABA66}_is1";
/// The search service's name.
pub const SERVICE: &str = "LinzaIndex";
/// The pipe the search service listens on.
pub const SERVICE_PIPE: &str = r"\\.\pipe\linza-indexd";
/// What the running program's own pipe starts with.
pub const PIPE_PREFIX: &str = r"\\.\pipe\linza";
/// What the names of saved passwords in Credential Manager start with.
pub const PASSWORD_PREFIX: &str = "Linza:";
/// The folder in `%TEMP%` for dropped files that are held for a moment.
pub const DROPS_DIR: &str = "Linza drops";
