//! Read-only game rule sources and lossless TGI syntax, without a gameplay evaluator.
#![forbid(unsafe_code)]

pub mod abilities;
pub mod actors;
pub mod camera;
pub mod collision_definition;
pub mod commander;
pub mod construction;
pub mod city_layouts;
pub mod denizen;
pub mod doodads;
pub mod economy_values;
pub mod ground;
pub mod init_inputs;
pub mod nations;
pub mod native;
pub mod objects;
pub mod property_inputs;
pub mod resources;
pub mod runtime;
pub mod sources;
pub mod states;
pub mod targets;
pub mod terrain_speed;
pub mod tgi;
pub mod turrets;
pub mod native_mobile_deployment;
pub mod settlement_completion;
pub mod native_builder_data;
pub mod native_member_property_data;
pub mod native_source_requirements;
mod query_memo;
