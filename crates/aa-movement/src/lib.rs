//! Original Mover order/ground-step control flow (0x5773c0 / 0x5774a0).
//!
//! World collision, terrain-aware position commits, component activation and
//! Mind/Character notifications are explicit required boundaries. This crate
//! neither invents a route nor substitutes a collision solver. Original turning
//! uses quantized native tables and is also an explicit provider, never host
//! `sin`/`cos`. A complete actor/world integration must implement these contracts.
#![forbid(unsafe_code)]

pub mod falling;
pub mod formation;
pub mod mover;
pub mod target;
pub mod transport_drop;

use aa_numeric::{Fast as Binary, Precision, pc53};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;

pub const MOVER_COMPONENT_SLOT: usize = 3;
pub const MIND_COMPONENT_SLOT: usize = 4;
pub const NATIVE_EPSILON_BITS: u32 = 0x38d1_b717;
pub const BYPASS_COLLISION_FLAG: u32 = 1 << 18;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MoverState {
    /// Native +0x10; Z is explicitly zeroed by the ground-order operation.
    pub destination: [f32; 3],
    /// Native +0x1c, distinct from stored speed +0x20.
    pub last_step_speed: f32,
    pub speed: f32,
    pub requested_speed: f32,
    /// Native +0x2c.
    pub acceleration: f32,
    /// Native +0x34, initialized elsewhere from maximum speed / turn radius.
    pub turn_rate: f32,
    /// Native +0x38; provided by the native path/AI layer, not normalized here.
    pub desired_direction: [f32; 3],
    /// Native +0x44 generation-bearing actor handle, zero normally means none.
    pub target_id: u32,
    /// Native +48 is not initialized by576920. Ordinary ground orders do not
    /// consume it; target-range branches require an explicit written value.
    pub target_range: Option<f32>,
    /// Native +0x4c.
    pub ignore_terrain_speed_limit: bool,
    /// Native +0x50; multiplication is performed on every step.
    pub speed_factor: f32,
    /// Native +0x54: bypass gradual turn when set.
    pub instant_turn: bool,
    /// Native +0x55.
    pub turning: bool,
    /// Native +0x56; falling is handled by a separate routine, not ground step.
    pub falling: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActorMotion {
    /// Native X/Y ground, Z up; no renderer-coordinate conversion.
    pub position: [f32; 3],
    pub facing: [f32; 3],
    /// Native actor+8 flags (bit18 collision bypass, bit17 facing lock),
    /// distinct from the body/property flag word at actor+0x100.
    pub flags: u32,
    pub has_mind: bool,
    pub has_character: bool,
    /// Character+0x24, tested before the resume callback.
    pub character_stopped: bool,
    /// Native actor+0xf8 pointee+0x38; interpretation supplied by actor/world layer.
    pub terrain_speed_limit: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct StepContext {
    /// The argument to 0x5774a0, used for acceleration only.
    pub acceleration_delta: f32,
    /// GWorld+0xe8, used for turning and displacement.
    pub world_delta: f32,
    pub terrain_minimum_move_speed: f32,
    /// Explicit x87 PC; no host or engine default is assumed.
    pub precision: Precision,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct GroundOrder {
    pub direction: [f32; 2],
    pub destination: [f32; 2],
    pub requested_speed: f32,
    pub speed_factor: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Event {
    ScheduleImmediate,
    CancelScheduled,
    DeactivateMover,
    /// Mind virtual+0x12c.
    DestinationReached,
    /// Mind virtual+0x130.
    TargetInRange,
    /// Mind virtual+0x134.
    TurnCompleted,
    /// The native variation/speed visual update; host may find no variation.
    SpeedChanged,
    CharacterStop,
    CharacterResume,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum StepKind {
    AlreadyAtDestination,
    TargetAlreadyInRange,
    Blocked,
    DestinationCrossed,
    TargetReachedAfterMove,
    Advanced,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepOutcome {
    pub kind: StepKind,
    /// Initial shape-in-range returns the Mind callback's AL; other paths true.
    pub native_success: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Numeric(#[from] aa_numeric::Error),
    #[error("nonfinite movement state/input")]
    NonFinite,
    #[error("native target-in-range path requires a Mind component")]
    MissingMind,
    #[error("native Mover target range was read before initialization")]
    UninitializedTargetRange,
    #[error("ground step cannot process the falling state")]
    Falling,
    #[error("turning provider: {0}")]
    Turning(String),
    #[error("the concrete original turning provider supports only explicit x87 PC53")]
    UnsupportedOriginalTurningPrecision,
    #[error("world boundary failed: {0}")]
    World(String),
}
pub type Result<T> = std::result::Result<T, Error>;

/// Required original geometry/world boundaries, with no permissive defaults.
/// Callback mutations are visible at the same subsequent field reads as native.
/// `set_facing` owns actor flag bit17/dirty-notification semantics (0x4eebe0).
/// `move_on_ground` owns height flags, tile locking and spatial updates (0x4eeb40).
/// A boundary failure stops the enclosing operation at that call. Earlier native
/// field writes/callback effects remain applied; these operations do not roll
/// back and callers must not automatically retry the step.
pub trait GroundWorld {
    type Collision;
    fn activate(&mut self, mover: &mut MoverState, actor: &mut ActorMotion) -> Result<bool>;
    fn target_position(&mut self, id: u32) -> Result<Option<[f32; 2]>>;
    fn shapes_in_range(&mut self, actor: &ActorMotion, id: u32, range: f32) -> Result<bool>;
    fn collision_at(
        &mut self,
        actor: &ActorMotion,
        xy: [f32; 2],
    ) -> Result<Option<Self::Collision>>;
    /// Storage-aware form for a live world that projects canonical component
    /// fields into MoverState. Such an adapter publishes current writes before
    /// the callback and refreshes both snapshots afterwards, including errors.
    /// The default is valid when the borrowed state is already authoritative.
    fn target_position_with_state(
        &mut self,
        id: u32,
        _mover: &mut MoverState,
        _actor: &mut ActorMotion,
    ) -> Result<Option<[f32; 2]>> {
        self.target_position(id)
    }
    fn shapes_in_range_with_state(
        &mut self,
        id: u32,
        range: f32,
        _mover: &mut MoverState,
        actor: &mut ActorMotion,
    ) -> Result<bool> {
        self.shapes_in_range(actor, id, range)
    }
    fn collision_at_with_state(
        &mut self,
        xy: [f32; 2],
        _mover: &mut MoverState,
        actor: &mut ActorMotion,
    ) -> Result<Option<Self::Collision>> {
        self.collision_at(actor, xy)
    }
    fn set_facing(
        &mut self,
        mover: &mut MoverState,
        actor: &mut ActorMotion,
        xy: [f32; 2],
    ) -> Result<()>;
    fn move_on_ground(
        &mut self,
        mover: &mut MoverState,
        actor: &mut ActorMotion,
        xy: [f32; 2],
    ) -> Result<()>;
    fn notify(
        &mut self,
        event: Event,
        mover: &mut MoverState,
        actor: &mut ActorMotion,
    ) -> Result<bool>;
    /// Mind virtual+0x154; caller only invokes when the actor has a Mind.
    fn blocked(
        &mut self,
        collision: &Self::Collision,
        facing: [f32; 2],
        mover: &mut MoverState,
        actor: &mut ActorMotion,
    ) -> Result<()>;
}

/// 0x445400 and 0x4454a0/e0 use original CRT/lookup semantics. Implementations
/// must be independently grounded; standard host trigonometry is not a default.
pub trait GroundTurning {
    fn signed_angle(&mut self, from: [f32; 2], to: [f32; 2], precision: Precision) -> Result<f32>;
    fn rotate(
        &mut self,
        from: [f32; 2],
        amount: f32,
        counterclockwise: bool,
        precision: Precision,
    ) -> Result<[f32; 2]>;
}

/// Original quantized/CRT turning in the explicitly supported PC53 domain.
/// The CRT precision-exception branch is skipped under PC53, so an inherited
/// sticky PE bit does not select a different intermediate rounding path.
/// This is not a claim that native game/thread defaults are always PC53.
#[derive(Debug, Default)]
pub struct OriginalTurning53;
impl GroundTurning for OriginalTurning53 {
    fn signed_angle(&mut self, from: [f32; 2], to: [f32; 2], precision: Precision) -> Result<f32> {
        if precision != Precision::Double53 {
            return Err(Error::UnsupportedOriginalTurningPrecision);
        }
        aa_trig::signed_angle(
            from.map(f32::to_bits),
            to.map(f32::to_bits),
            precision,
            false,
        )
        .map(f32::from_bits)
        .map_err(|error| Error::Turning(error.to_string()))
    }
    fn rotate(
        &mut self,
        from: [f32; 2],
        amount: f32,
        counterclockwise: bool,
        precision: Precision,
    ) -> Result<[f32; 2]> {
        if precision != Precision::Double53 {
            return Err(Error::UnsupportedOriginalTurningPrecision);
        }
        aa_trig::rotate(
            from.map(f32::to_bits),
            amount.to_bits(),
            !counterclockwise,
            precision,
        )
        .map(|bits| bits.map(f32::from_bits))
        .map_err(|error| Error::Turning(error.to_string()))
    }
}

/// Original quantized/CRT turning for any explicit x87 precision. The CRT
/// asin (`0x96d780`) takes its qword round trip (`0x977837`) when PC is not 53
/// and the sticky precision-exception flag is set; that flag, as pending at the
/// `0x445400` call inside the ground step, is an explicit caller input rather
/// than an assumed engine state (phase4-trig-angle covers both flag states).
#[derive(Debug, Clone, Copy)]
pub struct OriginalTurning {
    pub precision_exception_pending: bool,
}
impl GroundTurning for OriginalTurning {
    fn signed_angle(&mut self, from: [f32; 2], to: [f32; 2], precision: Precision) -> Result<f32> {
        aa_trig::signed_angle(
            from.map(f32::to_bits),
            to.map(f32::to_bits),
            precision,
            self.precision_exception_pending,
        )
        .map(f32::from_bits)
        .map_err(|error| Error::Turning(error.to_string()))
    }
    fn rotate(
        &mut self,
        from: [f32; 2],
        amount: f32,
        counterclockwise: bool,
        precision: Precision,
    ) -> Result<[f32; 2]> {
        aa_trig::rotate(
            from.map(f32::to_bits),
            amount.to_bits(),
            !counterclockwise,
            precision,
        )
        .map(|bits| bits.map(f32::from_bits))
        .map_err(|error| Error::Turning(error.to_string()))
    }
}

/// Concrete original-trig ground step for any explicit precision, with the
/// sticky precision-exception state at the `0x445400` call supplied
/// explicitly (the simulation thread runs PC53 with PE set every tick).
pub fn ground_step_original<W: GroundWorld>(
    mover: &mut MoverState,
    actor: &mut ActorMotion,
    context: StepContext,
    precision_exception_pending: bool,
    world: &mut W,
) -> Result<StepOutcome> {
    ground_step(
        mover,
        actor,
        context,
        world,
        &mut OriginalTurning {
            precision_exception_pending,
        },
    )
}

/// Concrete original-trig ground step. Rejects PC24/64 before any mutation or
/// world callback, rather than guessing their preceding x87 exception state.
pub fn ground_step_original_pc53<W: GroundWorld>(
    mover: &mut MoverState,
    actor: &mut ActorMotion,
    context: StepContext,
    world: &mut W,
) -> Result<StepOutcome> {
    if context.precision != Precision::Double53 {
        return Err(Error::UnsupportedOriginalTurningPrecision);
    }
    ground_step(mover, actor, context, world, &mut OriginalTurning53)
}

fn b(value: f32) -> Result<Binary> {
    Ok(Binary::from_f32_bits(value.to_bits())?)
}
fn stored(value: &Binary) -> Result<f32> {
    Ok(f32::from_bits(value.store_f32()?))
}
fn absolute(value: Binary) -> Binary {
    if value.is_negative_nonzero() {
        value.negated()
    } else {
        value
    }
}
fn xy(values: [f32; 3]) -> [f32; 2] {
    [values[0], values[1]]
}
#[inline]
fn validate(m: &MoverState, a: &ActorMotion) -> Result<()> {
    // Every field is local and has the same failure. Group independent
    // tests without short-circuit branches in the common finite case.
    let finite = |v: [f32; 3]| v[0].is_finite() & v[1].is_finite() & v[2].is_finite();
    if finite(m.destination)
        & finite(m.desired_direction)
        & finite(a.position)
        & finite(a.facing)
        & finite([m.last_step_speed, m.speed, m.requested_speed])
        & finite([m.acceleration, m.turn_rate, m.speed_factor])
        & a.terrain_speed_limit.is_finite()
    {
        Ok(())
    } else {
        Err(Error::NonFinite)
    }
}

#[inline]
fn finite_context(context: StepContext) -> bool {
    context.acceleration_delta.is_finite()
        & context.world_delta.is_finite()
        & context.terrain_minimum_move_speed.is_finite()
}

#[inline]
fn at_goal_pc53(m: &MoverState, a: &ActorMotion) -> bool {
    let dx = f64::from(m.destination[0]) - f64::from(a.position[0]);
    let dy = f64::from(m.destination[1]) - f64::from(a.position[1]);
    dx * dx + dy * dy < f64::from(f32::from_bits(NATIVE_EPSILON_BITS))
}
fn squared_distance(a: [f32; 2], c: [f32; 2], pc: Precision) -> Result<Binary> {
    let dx = b(a[0])?.sub(&b(c[0])?, pc)?;
    let dy = b(a[1])?.sub(&b(c[1])?, pc)?;
    Ok(dx.mul(&dx, pc)?.add(&dy.mul(&dy, pc)?, pc)?)
}

/// Distance squared compared with radius squared, before any single-precision
/// store. The caller chooses the native strict or inclusive boundary.
#[inline]
fn compare_range(a: [f32; 2], c: [f32; 2], radius: f32, pc: Precision) -> Result<Ordering> {
    if pc == Precision::Double53 {
        let dx = f64::from(a[0]) - f64::from(c[0]);
        let dy = f64::from(a[1]) - f64::from(c[1]);
        let sum = dx * dx + dy * dy;
        let r = f64::from(radius);
        if sum.is_finite() && r.is_finite() {
            return Ok(sum.partial_cmp(&(r * r)).expect("finite squared distance"));
        }
    }
    let sum = squared_distance(a, c, pc)?;
    let r = b(radius)?;
    Ok(sum.compare(&r.mul(&r, pc)?))
}

fn target_range(m: &MoverState) -> Result<f32> {
    let range = m.target_range.ok_or(Error::UninitializedTargetRange)?;
    if !range.is_finite() {
        return Err(Error::NonFinite);
    }
    Ok(range)
}

/// Complete 0x5773c0 operation. The precision radius comes from SVar cache+0x54;
/// callers supply the recovered value instead of assuming a numeric default.
pub fn begin_ground_motion<W: GroundWorld>(
    m: &mut MoverState,
    a: &mut ActorMotion,
    order: GroundOrder,
    precision_radius: f32,
    pc: Precision,
    world: &mut W,
) -> Result<bool> {
    validate(m, a)?;
    if !order
        .direction
        .into_iter()
        .chain(order.destination)
        .chain([order.requested_speed, order.speed_factor, precision_radius])
        .all(f32::is_finite)
    {
        return Err(Error::NonFinite);
    }
    if m.falling || !world.activate(m, a)? {
        return Ok(false);
    }
    m.destination = [order.destination[0], order.destination[1], 0.0];
    m.target_id = 0;
    m.desired_direction = [order.direction[0], order.direction[1], 0.0];
    if compare_range(xy(m.destination), xy(a.position), precision_radius, pc)? == Ordering::Less {
        // Deliberately retain old requested_speed and speed_factor in this path.
        m.speed = 0.0;
    } else {
        m.speed_factor = order.speed_factor;
        m.requested_speed = order.requested_speed;
    }
    world.notify(Event::ScheduleImmediate, m, a)?;
    Ok(true)
}

/// Complete 0x5767c0 stop operation; flags are native arguments, not guessed modes.
pub fn stop_ground_motion<W: GroundWorld>(
    m: &mut MoverState,
    a: &mut ActorMotion,
    keep_scheduled: bool,
    reset_speed: bool,
    world: &mut W,
) -> Result<()> {
    m.turning = false;
    if reset_speed {
        m.speed = 0.0;
    }
    m.last_step_speed = 0.0;
    if !keep_scheduled {
        world.notify(Event::CancelScheduled, m, a)?;
    }
    Ok(())
}

fn arrived<W: GroundWorld>(m: &mut MoverState, a: &mut ActorMotion, world: &mut W) -> Result<()> {
    world.notify(Event::CancelScheduled, m, a)?;
    world.notify(
        if a.has_mind {
            Event::DestinationReached
        } else {
            Event::DeactivateMover
        },
        m,
        a,
    )?;
    Ok(())
}

// At PC53 these expressions contain at most three binary32 factors. Their
// intermediate exponents fit comfortably in binary64, even for subnormal
// inputs. Keep the individual operations and binary32 store points intact.
#[inline]
fn scaled_step_pc53(speed: f32, factor: f32, delta: f32) -> Option<(f64, f32, f32)> {
    let scaled = f64::from(factor) * f64::from(speed);
    let speed = pc53::store(scaled)?;
    let travel = pc53::store(scaled * f64::from(delta))?;
    Some((scaled, speed, travel))
}

#[inline]
fn step_speed(m: &mut MoverState, delta: f32, pc: Precision) -> Result<(f32, bool)> {
    // Retain the unrounded product for both travel and the comparison.
    if pc == Precision::Double53
        && let Some((scaled, speed, travel)) = scaled_step_pc53(m.speed, m.speed_factor, delta)
        && m.last_step_speed.is_finite()
    {
        m.speed = speed;
        let change = (f64::from(m.last_step_speed) - scaled).abs();
        return Ok((travel, change >= f64::from(f32::from_bits(NATIVE_EPSILON_BITS))));
    }
    step_speed_general(m, delta, pc)
}

fn step_speed_general(m: &mut MoverState, delta: f32, pc: Precision) -> Result<(f32, bool)> {
    let scaled = b(m.speed_factor)?.mul(&b(m.speed)?, pc)?;
    m.speed = stored(&scaled)?;
    let travel = stored(&scaled.mul(&b(delta)?, pc)?)?;
    let epsilon = Binary::from_f32_bits(NATIVE_EPSILON_BITS)?;
    let change = absolute(b(m.last_step_speed)?.sub(&scaled, pc)?);
    Ok((travel, change.compare(&epsilon) != Ordering::Less))
}

#[inline]
fn accelerated_speed(delta: f32, acceleration: f32, speed: f32, pc: Precision) -> Result<f32> {
    if pc == Precision::Double53
        && let Some(value) = pc53::store(f64::from(delta) * f64::from(acceleration) + f64::from(speed))
    {
        return Ok(value);
    }
    stored(&b(delta)?.mul(&b(acceleration)?, pc)?.add(&b(speed)?, pc)?)
}

#[inline]
fn counterclockwise(facing: [f32; 2], desired: [f32; 2], pc: Precision) -> Result<bool> {
    if pc == Precision::Double53 {
        // Two binary32 factors per product. Keep the comparison extended,
        // including a cross product too small to survive a binary32 store.
        let cross = f64::from(facing[0]) * f64::from(desired[1])
            + -f64::from(facing[1]) * f64::from(desired[0]);
        if cross.is_finite() {
            return Ok(cross >= 0.0);
        }
    }
    let cross = b(facing[0])?.mul(&b(desired[1])?, pc)?.add(
        &b(facing[1])?.negated().mul(&b(desired[0])?, pc)?,
        pc,
    )?;
    Ok(cross.compare(&b(0.0)?) != Ordering::Less)
}

/// Speed after the native acceleration and terrain checks, before the
/// formation factor. No callback occurs between these calculations.
#[inline]
fn ground_speed(m: &MoverState, a: &ActorMotion, context: StepContext) -> Result<f32> {
    let mut speed = m.speed;
    if speed != m.requested_speed {
        if m.acceleration != 0.0 && m.requested_speed > speed {
            speed = accelerated_speed(context.acceleration_delta, m.acceleration, speed, context.precision)?;
            if speed > m.requested_speed {
                speed = m.requested_speed;
            }
        } else {
            speed = m.requested_speed;
        }
    }
    if !m.ignore_terrain_speed_limit && a.terrain_speed_limit > 0.0 {
        let limit = a.terrain_speed_limit.max(context.terrain_minimum_move_speed);
        if limit < speed {
            speed = limit;
        }
    }
    Ok(speed)
}

#[inline]
fn step_position_pc53(
    m: &MoverState,
    position: [f32; 2],
    facing: [f32; 2],
    mut travel: f32,
) -> Option<(bool, [f32; 2])> {
    let [x, y] = position.map(f64::from);
    let dx = f64::from(m.destination[0]) - x;
    let dy = f64::from(m.destination[1]) - y;
    let projection = pc53::store(
        dy * f64::from(m.desired_direction[1]) + dx * f64::from(m.desired_direction[0]),
    )?;
    let crossed = projection <= travel;
    if crossed && projection > 0.0 && xy(m.desired_direction) == facing && projection < travel {
        travel = projection;
    }
    let travel = f64::from(travel);
    let candidate = [
        pc53::store(f64::from(facing[0]) * travel + x)?,
        pc53::store(travel * f64::from(facing[1]) + y)?,
    ];
    Some((crossed, candidate))
}

fn step_position_general(
    m: &MoverState,
    position: [f32; 2],
    facing: [f32; 2],
    mut travel: f32,
    pc: Precision,
) -> Result<(bool, [f32; 2])> {
    let dx = b(m.destination[0])?.sub(&b(position[0])?, pc)?;
    let dy = b(m.destination[1])?.sub(&b(position[1])?, pc)?;
    let projection = stored(
        &dy.mul(&b(m.desired_direction[1])?, pc)?
            .add(&dx.mul(&b(m.desired_direction[0])?, pc)?, pc)?,
    )?;
    let crossed = projection <= travel;
    if crossed && projection > 0.0 && xy(m.desired_direction) == facing && projection < travel {
        travel = projection;
    }
    let candidate = [
        stored(&b(facing[0])?.mul(&b(travel)?, pc)?.add(&b(position[0])?, pc)?)?,
        stored(&b(travel)?.mul(&b(facing[1])?, pc)?.add(&b(position[1])?, pc)?)?,
    ];
    Ok((crossed, candidate))
}

/// Candidate for an overlap scan to check alongside the current position.
/// Uses the same straight movement, terrain cap and destination crossing
/// as the ground step, without executing callbacks or changing state.
/// The actual step may terminate early or callbacks may change its inputs.
/// Only reuse a collision result if the final candidate matches and the
/// world and collision policy have remained unchanged.
#[inline]
pub fn predict_straight_step_pc53(
    mover: &MoverState,
    actor: &ActorMotion,
    context: StepContext,
) -> Option<[f32; 2]> {
    if context.precision != Precision::Double53
        || mover.falling
        || xy(actor.facing) != xy(mover.desired_direction)
        || actor.flags & BYPASS_COLLISION_FLAG != 0
        || !finite_context(context)
        || validate(mover, actor).is_err()
        || at_goal_pc53(mover, actor)
    {
        return None;
    }
    let speed = ground_speed(mover, actor, context).ok()?;
    let (_, _, travel) = scaled_step_pc53(speed, mover.speed_factor, context.world_delta)?;
    let (_, candidate) = step_position_pc53(mover, xy(actor.position), xy(actor.facing), travel)?;
    Some(candidate)
}

/// Entire native 0x5774a0 ground-step branch structure. The outer scheduler,
/// falling/aircraft dispatch and path/AI destination producer are not included.
pub fn ground_step<W: GroundWorld, T: GroundTurning>(
    m: &mut MoverState,
    a: &mut ActorMotion,
    context: StepContext,
    world: &mut W,
    turning: &mut T,
) -> Result<StepOutcome> {
    validate(m, a)?;
    if m.falling {
        return Err(Error::Falling);
    }
    if !finite_context(context) {
        return Err(Error::NonFinite);
    }
    let pc = context.precision;
    let outcome = |kind| StepOutcome {
        kind,
        native_success: true,
    };
    let at_goal = if pc == Precision::Double53 {
        at_goal_pc53(m, a)
    } else {
        let epsilon = Binary::from_f32_bits(NATIVE_EPSILON_BITS)?;
        squared_distance(xy(m.destination), xy(a.position), pc)?.compare(&epsilon) == Ordering::Less
    };
    if at_goal {
        m.turning = false;
        m.speed = 0.0;
        m.last_step_speed = 0.0;
        arrived(m, a, world)?;
        return Ok(outcome(StepKind::AlreadyAtDestination));
    }
    if world.target_position_with_state(m.target_id, m, a)?.is_some()
        && world.shapes_in_range_with_state(m.target_id, target_range(m)?, m, a)?
    {
        if !a.has_mind {
            return Err(Error::MissingMind);
        }
        let native_success = world.notify(Event::TargetInRange, m, a)?;
        return Ok(StepOutcome {
            kind: StepKind::TargetAlreadyInRange,
            native_success,
        });
    }
    let mut facing = xy(a.facing);
    m.turning = false;
    if facing != xy(m.desired_direction) {
        let angle = turning.signed_angle(facing, xy(m.desired_direction), pc)?;
        let amount = if pc == Precision::Double53
            && let Some(value) = pc53::store(f64::from(context.world_delta) * f64::from(m.turn_rate))
        {
            value
        } else {
            stored(&b(context.world_delta)?.mul(&b(m.turn_rate)?, pc)?)?
        };
        if !angle.is_finite() {
            return Err(Error::NonFinite);
        }
        if amount != 0.0 && !m.instant_turn {
            if angle.abs() <= amount.abs() {
                facing = xy(m.desired_direction);
                if a.has_mind {
                    world.notify(Event::TurnCompleted, m, a)?;
                }
            } else {
                m.turning = true;
                let left = counterclockwise(facing, xy(m.desired_direction), pc)?;
                facing = turning.rotate(facing, amount, left, pc)?;
                if !facing.into_iter().all(f32::is_finite) {
                    return Err(Error::NonFinite);
                }
            }
        } else {
            facing = xy(m.desired_direction);
        }
        world.set_facing(m, a, facing)?;
    }
    m.speed = ground_speed(m, a, context)?;
    let (travel, changed) = step_speed(m, context.world_delta, pc)?;
    if changed {
        world.notify(Event::SpeedChanged, m, a)?;
    }
    m.last_step_speed = m.speed;
    // The speed notification may change either position or direction.
    let (crossed, candidate) = if pc == Precision::Double53
        && let Some(step) = step_position_pc53(m, xy(a.position), facing, travel)
    {
        step
    } else {
        step_position_general(m, xy(a.position), facing, travel, pc)?
    };
    if a.flags & BYPASS_COLLISION_FLAG == 0
        && let Some(collision) = world.collision_at_with_state(candidate, m, a)?
    {
        if a.has_character {
            world.notify(Event::CharacterStop, m, a)?;
        }
        if a.has_mind {
            world.blocked(&collision, facing, m, a)?;
        }
        m.last_step_speed = 0.0;
        return Ok(outcome(StepKind::Blocked));
    }
    if a.has_character && a.character_stopped {
        world.notify(Event::CharacterResume, m, a)?;
    }
    world.move_on_ground(m, a, candidate)?;
    m.last_step_speed = m.speed;
    if crossed {
        m.turning = false;
        m.last_step_speed = 0.0;
        arrived(m, a, world)?;
        return Ok(outcome(StepKind::DestinationCrossed));
    }
    if let Some(position) = world.target_position_with_state(m.target_id, m, a)? {
        if compare_range(position, xy(a.position), target_range(m)?, pc)? != Ordering::Greater {
            if !a.has_mind {
                return Err(Error::MissingMind);
            }
            world.notify(Event::TargetInRange, m, a)?;
            return Ok(outcome(StepKind::TargetReachedAfterMove));
        }
    }
    Ok(outcome(StepKind::Advanced))
}
pub mod aircraft;
pub mod aircraft_follow;
pub mod aircraft_follow_target;
pub mod aircraft_move_state;
pub mod aircraft_rotate;
pub mod borrowed_formation;
pub mod group_orders;
pub mod mover_activation;

#[test]
fn pc53_turn_direction_preserves_small_cross_products_and_exact_ties() {
    let pc = Precision::Double53;
    let tiny = f32::from_bits(1);
    let values = [-f32::MAX, -1.0, -tiny, -0.0, 0.0, tiny, 1.0, f32::MAX];
    for x in values {
        for y in values {
            for d in values {
                let a = b(x).unwrap().mul(&b(d).unwrap(), pc).unwrap();
                let c = b(y).unwrap().negated().mul(&b(x).unwrap(), pc).unwrap();
                let expected = a.add(&c, pc).unwrap().compare(&b(0.0).unwrap()) != Ordering::Less;
                assert_eq!(counterclockwise([x, y], [x, d], pc).unwrap(), expected);
            }
        }
    }
    assert!(counterclockwise([f32::NAN, 0.0], [0.0, 1.0], pc).is_err());
}

#[test]
fn ground_range_and_acceleration_observe_pc53_boundaries() {
    let pc = Precision::Double53;
    let values = [
        0.0, -0.0, f32::from_bits(1), f32::MIN_POSITIVE, 0.0625, -0.625,
        f32::from_bits(1.0f32.to_bits() - 1), 1.0, f32::MAX, -f32::MAX,
        f32::INFINITY, f32::NAN,
    ];
    for x in values {
        for y in values {
            for radius in values {
                let expected = (|| -> Result<Ordering> {
                    let sum = squared_distance([x, y], [0.; 2], pc)?;
                    let r = b(radius)?;
                    Ok(sum.compare(&r.mul(&r, pc)?))
                })();
                let actual = compare_range([x, y], [0.; 2], radius, pc);
                assert_eq!(actual.map_err(|e| e.to_string()), expected.map_err(|e| e.to_string()));
                let expected = (|| -> Result<f32> {
                    stored(&b(x)?.mul(&b(y)?, pc)?.add(&b(radius)?, pc)?)
                })();
                let bits = |v: Result<f32>| v.map(f32::to_bits).map_err(|e| e.to_string());
                assert_eq!(bits(accelerated_speed(x, y, radius, pc)), bits(expected));
            }
        }
    }
}

#[cfg(test)]
fn test_ground_mover() -> MoverState {
    MoverState {
        destination: [0.; 3],
        last_step_speed: 0.,
        speed: 0.,
        requested_speed: 0.,
        acceleration: 0.,
        turn_rate: 0.,
        desired_direction: [0.; 3],
        target_id: 0,
        target_range: None,
        ignore_terrain_speed_limit: false,
        speed_factor: 0.,
        instant_turn: false,
        turning: false,
        falling: false,
    }
}

#[test]
fn ground_pc53_steps_match_general_stores_and_crossing_decisions() {
    let pc = Precision::Double53;
    let mut m = test_ground_mover();
    let mut seed = 73u32;
    let mut next = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        seed
    };
    for i in 0..4096 {
        // Mix ordinary steps, projections on either side of a crossing,
        // signed zeros, underflow, and overflow at either store.
        let speed = [2.875, 0., -0., f32::MAX, f32::from_bits(1), 4.7][i % 6];
        let delta = [0.0625, 0.064, 1.5, 2.][i % 4];
        m.speed = speed;
        m.speed_factor = [0.9, 1., 1.25, 0.5, 0.75][i % 5];
        m.last_step_speed = speed * m.speed_factor + f32::from_bits(NATIVE_EPSILON_BITS);
        let mut reference = m.clone();
        let fast = step_speed(&mut m, delta, pc);
        let full = step_speed_general(&mut reference, delta, pc);
        assert_eq!(m.speed.to_bits(), reference.speed.to_bits());
        assert_eq!(fast.is_err(), full.is_err());
        let Ok((travel, changed)) = fast else { continue };
        let (expected, expected_change) = full.unwrap();
        assert_eq!((travel.to_bits(), changed), (expected.to_bits(), expected_change));

        let x = f32::from_bits(next() & 0xfeff_ffff);
        let y = f32::from_bits(next() & 0xfeff_ffff);
        let facing = if i % 2 == 0 { [1., -0.] } else { [0.6, 0.8] };
        m.desired_direction = [facing[0], facing[1], 0.];
        m.destination = [x + travel * 0.5, y, 0.];
        let position = if i % 3 == 0 { [y, x] } else { [x, y] };
        let actual = step_position_pc53(&m, position, facing, travel);
        let expected = step_position_general(&m, position, facing, travel, pc).ok();
        let bits = |(crossed, p): (bool, [f32; 2])| (crossed, p.map(f32::to_bits));
        assert_eq!(actual.map(bits), expected.map(bits));
    }
}

#[cfg(test)]
mod straight_prediction_tests {
    use super::*;

    #[derive(Default)]
    struct Scan {
        candidate: Option<[u32; 2]>,
        move_on_notification: bool,
    }

    impl GroundWorld for Scan {
        type Collision = ();

        fn activate(&mut self, _: &mut MoverState, _: &mut ActorMotion) -> Result<bool> {
            unreachable!()
        }
        fn target_position(&mut self, _: u32) -> Result<Option<[f32; 2]>> {
            Ok(None)
        }
        fn shapes_in_range(&mut self, _: &ActorMotion, _: u32, _: f32) -> Result<bool> {
            unreachable!()
        }
        fn collision_at(&mut self, _: &ActorMotion, point: [f32; 2]) -> Result<Option<()>> {
            self.candidate = Some(point.map(f32::to_bits));
            Ok(None)
        }
        fn set_facing(&mut self, _: &mut MoverState, _: &mut ActorMotion, _: [f32; 2]) -> Result<()> {
            unreachable!()
        }
        fn move_on_ground(
            &mut self,
            _: &mut MoverState,
            actor: &mut ActorMotion,
            point: [f32; 2],
        ) -> Result<()> {
            assert_eq!(self.candidate, Some(point.map(f32::to_bits)));
            actor.position[..2].copy_from_slice(&point);
            Ok(())
        }
        fn notify(&mut self, event: Event, _: &mut MoverState, actor: &mut ActorMotion) -> Result<bool> {
            if self.move_on_notification && event == Event::SpeedChanged {
                actor.position[1] += 4.0;
            }
            Ok(true)
        }
        fn blocked(
            &mut self,
            _: &(),
            _: [f32; 2],
            _: &mut MoverState,
            _: &mut ActorMotion,
        ) -> Result<()> {
            unreachable!()
        }
    }

    fn setup() -> (MoverState, ActorMotion, StepContext) {
        let actor = ActorMotion {
            position: [17.0, -0.0, 3.0],
            facing: [1.0, -0.0, 0.0],
            flags: 0,
            has_mind: true,
            has_character: false,
            character_stopped: false,
            terrain_speed_limit: 0.0,
        };
        let mover = MoverState {
            speed: 3.0,
            requested_speed: 3.0,
            speed_factor: 1.0,
            destination: [18.0, 0.0, 0.0],
            desired_direction: actor.facing,
            ..test_ground_mover()
        };
        let context = StepContext {
            acceleration_delta: 0.03125,
            world_delta: 0.0625,
            terrain_minimum_move_speed: 1.0,
            precision: Precision::Double53,
        };
        (mover, actor, context)
    }

    #[test]
    fn straight_hint_matches_collision_input_bit_for_bit() {
        for i in 0..2048 {
            let (mut mover, mut actor, mut context) = setup();
            mover.requested_speed = [0.75, 3.0, 7.75, 3.25][i % 4];
            mover.acceleration = [0.0, 0.01, 100.0][i % 3];
            mover.speed_factor = [0.625, 0.0, 1.0, 1.481, 1.25][i % 5];
            actor.terrain_speed_limit = [0.0, 0.5, 2.875, 4.0][(i / 4) % 4];
            mover.ignore_terrain_speed_limit = i & 16 != 0;
            if i & 32 != 0 {
                actor.facing = [0.6, 0.8, 0.0];
                mover.desired_direction = actor.facing;
            }
            mover.destination[0] = [16.9, 17.025, 18.0, 19.0][(i / 64) % 4];
            context.world_delta = [0.0625, 0.064][(i / 256) % 2];
            let hint = predict_straight_step_pc53(&mover, &actor, context).unwrap();
            let mut scan = Scan::default();
            ground_step_original_pc53(&mut mover, &mut actor, context, &mut scan).unwrap();
            assert_eq!(Some(hint.map(f32::to_bits)), scan.candidate, "case {i}");
        }
    }

    #[test]
    fn hint_caps_speed_before_scaling_and_stops_at_the_destination() {
        let (mut mover, mut actor, context) = setup();
        mover.requested_speed = 8.0;
        mover.acceleration = 32.0;
        mover.speed_factor = 0.5;
        // Accelerate by 32/32, scale by a half, then travel for 1/16.
        let predicted_x = |m: &MoverState, a: &ActorMotion| {
            predict_straight_step_pc53(m, a, context).unwrap()[0]
        };
        assert_eq!(predicted_x(&mover, &actor), 17.125);
        actor.terrain_speed_limit = 2.0;
        assert_eq!(predicted_x(&mover, &actor), 17.0625);
        actor.terrain_speed_limit = 0.25;
        assert_eq!(predicted_x(&mover, &actor), 17.03125);
        mover.ignore_terrain_speed_limit = true;
        assert_eq!(predicted_x(&mover, &actor), 17.125);
        mover.destination[0] = 17.015625;
        assert_eq!(predicted_x(&mover, &actor), mover.destination[0]);
    }

    #[test]
    fn callback_position_overrides_the_hint() {
        let (mut mover, mut actor, context) = setup();
        let hint = predict_straight_step_pc53(&mover, &actor, context).unwrap();
        let mut scan = Scan { move_on_notification: true, ..Scan::default() };
        ground_step_original_pc53(&mut mover, &mut actor, context, &mut scan).unwrap();
        assert_eq!(hint[1], 0.0);
        assert_eq!(actor.position[1], 4.0);
    }

    #[test]
    fn no_hint_for_turns_unsupported_states_or_overflow() {
        let (mover, actor, context) = setup();
        for precision in [Precision::Single24, Precision::Extended64] {
            assert!(predict_straight_step_pc53(&mover, &actor, StepContext { precision, ..context }).is_none());
        }
        for excluded in [
            MoverState { destination: actor.position, ..mover.clone() },
            MoverState { desired_direction: [0.0, 1.0, 0.0], ..mover.clone() },
            MoverState { falling: true, ..mover.clone() },
            MoverState { speed_factor: f32::MAX, ..mover.clone() },
            MoverState { speed: f32::NAN, ..mover.clone() },
        ] {
            assert!(predict_straight_step_pc53(&excluded, &actor, context).is_none());
        }
        let bypass = ActorMotion { flags: BYPASS_COLLISION_FLAG, ..actor };
        assert!(predict_straight_step_pc53(&mover, &bypass, context).is_none());
    }
}
