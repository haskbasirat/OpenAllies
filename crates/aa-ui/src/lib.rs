//! User-interface behaviour (AA.exe reference): TGI interface/template
//! loading, view elements, widgets, layout units, focus/input and command
//! dispatch. The UI builds a renderer-neutral draw list
//! for each screen.
#![forbid(unsafe_code)]

pub mod control_load;
pub mod controls;
pub mod credits;
pub mod data;
pub mod draw;
pub mod fonts;
pub mod fs;
pub mod game_interface_update;
pub mod geometry;
pub mod hotkeys;
pub mod hud;
pub mod layout;
pub mod loading_refresh;
pub mod message_box;
pub mod message_log;
pub mod minimap;
pub mod node;
pub mod options;
pub mod press_pick;
pub mod resources;
pub mod rdraw;
pub mod rtext;
pub mod screens;
pub mod sprite;
pub mod staging;
pub mod state;
pub mod text;
pub mod tgi;
pub mod ui;
pub mod application_random;
pub mod ui_controls;
pub mod uvars;
pub mod ve;
pub mod widget;
pub mod view_variables;
mod message_variables;
pub mod native_messages;
mod camera_source;
