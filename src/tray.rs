// xoomit - On-screen zoom and annotation tool for X11
// Copyright (C) 2026 Sara01-s
//
// This program is free software; you can redistribute it and/or modify
// it under the terms of the GNU General Public License as published by
// the Free Software Foundation; either version 2 of the License, or
// (at your option) any later version.

//! Tray icon. Uses GtkStatusIcon (XEmbed), the protocol i3bar, polybar,
//! tint2, XFCE and most X11 panels understand. gtk-rs does not wrap it any
//! more, so it is driven through gtk-sys and GObject signals.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk::glib::{self, translate::*};
use gtk::prelude::*;

use crate::icon;

/// Builds the menu shown on right click; called every time so it shows the
/// current shortcuts.
pub type MenuBuilder = Box<dyn Fn() -> gtk::Menu>;

pub struct Tray {
    obj: glib::Object,
    /// The open menu must stay alive while it is shown.
    _menu: Rc<RefCell<Option<gtk::Menu>>>,
    /// Shows the recording icon instead of the normal one.
    recording: Rc<Cell<bool>>,
    size: Rc<Cell<i32>>,
}

impl Tray {
    pub fn new(on_activate: impl Fn() + 'static, build_menu: MenuBuilder) -> Self {
        let obj: glib::Object = unsafe { from_glib_full(gtk_sys::gtk_status_icon_new() as *mut glib::gobject_ffi::GObject) };
        let tray = Self {
            obj,
            _menu: Rc::new(RefCell::new(None)),
            recording: Rc::new(Cell::new(false)),
            size: Rc::new(Cell::new(22)),
        };
        tray.set_pixbuf();
        unsafe {
            let title = "xoomit".to_glib_none();
            gtk_sys::gtk_status_icon_set_title(tray.ptr(), title.0);
        }
        tray.set_tooltip(&crate::i18n::tr("tray.tooltip"));

        tray.obj.connect_local("activate", false, move |_| {
            on_activate();
            None
        });
        {
            let menu_slot = tray._menu.clone();
            tray.obj.connect_local("popup-menu", false, move |args| {
                let button: u32 = args[1].get().unwrap_or(3);
                let time: u32 = args[2].get().unwrap_or(0);
                let menu = build_menu();
                menu.show_all();
                menu.popup_easy(button, time);
                *menu_slot.borrow_mut() = Some(menu);
                None
            });
        }
        {
            let obj = tray.obj.clone();
            let (recording, size_slot) = (tray.recording.clone(), tray.size.clone());
            tray.obj.connect_local("size-changed", false, move |args| {
                let size: i32 = args[1].get().unwrap_or(22);
                size_slot.set(size);
                if let Some(pb) = icon::pixbuf_for(size, recording.get()) {
                    unsafe {
                        gtk_sys::gtk_status_icon_set_from_pixbuf(
                            obj.as_ptr() as *mut gtk_sys::GtkStatusIcon,
                            pb.to_glib_none().0,
                        );
                    }
                }
                Some(true.to_value())
            });
        }
        tray
    }

    fn ptr(&self) -> *mut gtk_sys::GtkStatusIcon {
        self.obj.as_ptr() as *mut gtk_sys::GtkStatusIcon
    }

    fn set_pixbuf(&self) {
        if let Some(pb) = icon::pixbuf_for(self.size.get(), self.recording.get()) {
            unsafe { gtk_sys::gtk_status_icon_set_from_pixbuf(self.ptr(), pb.to_glib_none().0) };
        }
    }

    pub fn set_recording(&self, on: bool) {
        if self.recording.replace(on) != on {
            self.set_pixbuf();
        }
    }

    pub fn set_tooltip(&self, text: &str) {
        let text = text.to_glib_none();
        unsafe { gtk_sys::gtk_status_icon_set_tooltip_text(self.ptr(), text.0) };
    }

    pub fn set_visible(&self, visible: bool) {
        unsafe { gtk_sys::gtk_status_icon_set_visible(self.ptr(), visible.into_glib()) };
    }
}
