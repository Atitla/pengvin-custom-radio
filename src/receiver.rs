//! Read-only radio queries for title 1.0.2.1. Called only on the script thread.
use pengvin_mod::hooks::Natives;
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Default)]
struct SpeakerScan {
    checked: Option<Instant>,
    level: Option<u8>,
}

pub struct Receiver {
    api: Natives,
    player: u64,
    vehicle: u64,
    seated: u64,
    radio: u64,
    retuning: u64,
    station: u64,
    index: u64,
    local_power: u64,
    entity_power: u64,
    player_station: u64,
    entity_station: u64,
    exists: u64,
    object: u64,
    coords: u64,
    speakers: Mutex<SpeakerScan>,
    paused: u64,
    frame_time: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Disabled,
    WaitingForPlayer,
    Paused,
    Personal {
        local_on: bool,
        player_station: u32,
        ped_on: bool,
        ped_station: u32,
        retuning: bool,
    },
    Speaker(u8),
    Failed(&'static str),
    Car {
        has_radio: bool,
        retuning: bool,
        station: u32,
        index: u32,
        local_on: bool,
        car_on: bool,
    },
}

impl State {
    pub fn can_show_wheel(self) -> bool {
        matches!(
            self,
            Self::Car { .. } | Self::Personal { .. } | Self::Speaker(_)
        )
    }

    pub fn gain(self) -> f32 {
        match self {
            Self::Speaker(percent) => f32::from(percent) / 100.0,
            _ => 1.0,
        }
    }

    pub fn selected(self) -> bool {
        use crate::station::{STATION_KEY, STOCK_UNLOCKED};
        match self {
            Self::Car {
                has_radio: true,
                retuning: false,
                station: STATION_KEY,
                index,
                car_on: true,
                ..
            } => index == STOCK_UNLOCKED as u32,
            // Each power flag belongs to its own station query. The player's
            // remembered vehicle index is irrelevant to a personal receiver.
            Self::Personal {
                local_on,
                player_station,
                ped_on,
                ped_station,
                retuning: false,
            } => {
                (local_on && player_station == STATION_KEY)
                    || (ped_on && ped_station == STATION_KEY)
            }
            Self::Speaker(1..) => true,
            _ => false,
        }
    }
}

impl Receiver {
    pub fn resolve(api: Natives) -> Result<Self, String> {
        let find = |name| {
            api.resolve(name)
                .filter(|&id| api.exists(id))
                .ok_or_else(|| format!("Missing game function {name}"))
        };
        Ok(Self {
            api,
            player: find("PLAYER::PLAYER_PED_ID")?,
            vehicle: find("PED::GET_VEHICLE_PED_IS_USING")?,
            seated: find("PED::IS_PED_SITTING_IN_ANY_VEHICLE")?,
            radio: find("AUDIO::DOES_PLAYER_VEH_HAVE_RADIO")?,
            retuning: find("AUDIO::IS_RADIO_RETUNING")?,
            station: find("AUDIO::GET_RADIO_STATION_NAME")?,
            index: find("AUDIO::GET_PLAYER_RADIO_STATION_INDEX")?,
            local_power: find("AUDIO::_GET_LOCAL_PLAYER_RADIO_IS_ON")?,
            entity_power: find("AUDIO::_GET_ENTITY_RADIO_IS_ON")?,
            player_station: find("AUDIO::_GET_PLAYER_RADIO_STATION_HASH")?,
            entity_station: find("AUDIO::_GET_ENTITY_RADIO_STATION")?,
            exists: find("ENTITY::DOES_ENTITY_EXIST")?,
            object: find("ENTITY::IS_ENTITY_AN_OBJECT")?,
            speakers: Mutex::default(),
            coords: find("ENTITY::GET_ENTITY_COORDS")?,
            paused: find("MISC::_GET_PAUSE_STATE_FLAGS")?,
            frame_time: find("MISC::GET_FRAME_TIME")?,
        })
    }

    pub fn sample(&self) -> State {
        self.read().unwrap_or_else(State::Failed)
    }

    // Private helpers called only from read() on the script thread. Entity
    // handles occupy two cells. The optional third boolean is always false.
    fn powered(&self, [lo, hi]: [u64; 2]) -> Option<bool> {
        unsafe { self.api.call::<1>(self.entity_power, &[lo, hi, 0]) }.map(|[v]| v as u8 != 0)
    }

    fn station_of(&self, entity: [u64; 2]) -> Option<u32> {
        unsafe { self.api.call::<1>(self.entity_station, &entity) }.map(|[v]| v as u32)
    }

    fn position(&self, [lo, hi]: [u64; 2]) -> Option<[f32; 3]> {
        let [xy, z] = unsafe { self.api.call::<2>(self.coords, &[lo, hi, 0]) }?;
        Some([xy as u32, (xy >> 32) as u32, z as u32].map(f32::from_bits))
    }

    fn speaker_level(&self, ped: [u64; 2]) -> Option<u8> {
        // Keep entity calls bounded even at high frame rates. Never cache the
        // player's own receiver, pause state, or vehicle power.
        let mut scan = self.speakers.lock().ok()?;
        if scan
            .checked
            .is_some_and(|at| at.elapsed() < Duration::from_millis(50))
        {
            return scan.level;
        }
        let mut listener = None;
        scan.checked = Some(Instant::now());
        scan.level = crate::station::speakers::handles()
            .into_iter()
            .filter_map(|entity| {
                let yes =
                    |id| unsafe { self.api.call::<1>(id, &entity) }.is_some_and(|[v]| v as u8 != 0);
                if !yes(self.exists)
                    || !yes(self.object)
                    || !self.powered(entity)?
                    || self.station_of(entity)? != crate::station::STATION_KEY
                {
                    return None;
                }
                let me = *listener
                    .get_or_insert_with(|| self.position(ped))
                    .as_ref()?;
                let pos = self.position(entity)?;
                let distance = (pos[0] - me[0]).hypot(pos[1] - me[1]).hypot(pos[2] - me[2]);
                speaker_gain(distance)
            })
            .max();
        scan.level
    }

    fn read(&self) -> Result<State, &'static str> {
        if !self.api.on_script_thread() {
            return Err("script thread");
        }
        // SAFETY: PengVIn has verified these handlers. Pass both cells of the ped
        // and vehicle handles plus explicit false for each third boolean argument.
        unsafe {
            let scalar = |id, name| self.api.call::<1>(id, &[]).map(|[v]| v as u32).ok_or(name);
            // Pause menus can keep rendering with a positive frame time.
            if scalar(self.paused, "pause state")? as u8 != 0 {
                return Ok(State::Paused);
            }
            let dt = f32::from_bits(scalar(self.frame_time, "frame time")?);
            if !dt.is_finite() || dt <= 0.0 {
                return Ok(State::Paused);
            }
            let ped = self.api.call::<2>(self.player, &[]).ok_or("player")?;
            if ped == [0; 2] {
                return Ok(State::WaitingForPlayer);
            }
            let seated = self.api.call::<1>(self.seated, &ped).ok_or("seated")?[0] as u8 != 0;
            // A bicycle has no receiver of its own.
            if !seated || scalar(self.radio, "vehicle radio")? as u8 == 0 {
                let retuning = scalar(self.retuning, "retuning")? as u8 != 0;
                let personal = State::Personal {
                    retuning,
                    local_on: scalar(self.local_power, "local power")? as u8 != 0,
                    player_station: scalar(self.player_station, "player station")?,
                    ped_on: self.powered(ped).ok_or("headphone power")?,
                    ped_station: self.station_of(ped).ok_or("headphone station")?,
                };
                if !retuning
                    && !personal.selected()
                    && let Some(level) = self.speaker_level(ped)
                {
                    return Ok(State::Speaker(level));
                }
                return Ok(personal);
            }
            let [lo, hi] = self
                .api
                .call::<2>(self.vehicle, &[ped[0], ped[1], 0])
                .ok_or("vehicle")?;
            if [lo, hi] == [0; 2] {
                return Err("empty seated vehicle");
            }
            let car_on = self.powered([lo, hi]).ok_or("car power")?;
            let index = scalar(self.index, "index")?;
            // Off can retain the custom station's index. Never use the name alone.
            let station = if index <= crate::station::STOCK_UNLOCKED as u32 {
                self.api
                    .call::<1>(self.station, &[index as u64])
                    .ok_or("station name")?[0] as u32
            } else {
                0
            };
            Ok(State::Car {
                has_radio: true,
                retuning: scalar(self.retuning, "retuning")? as u8 != 0,
                station,
                index,
                local_on: scalar(self.local_power, "local power")? as u8 != 0,
                car_on,
            })
        }
    }
}

#[test]
fn only_a_powered_custom_receiver_can_play() {
    let selected = |station, index, car_on| {
        State::Car {
            station,
            index,
            car_on,
            retuning: false,
            has_radio: true,
            local_on: false,
        }
        .selected()
    };
    let key = crate::station::STATION_KEY;
    assert!(selected(key, 22, true));
    assert!(!selected(key, 22, false));
    assert!(!selected(123, 22, true));
    assert!(!selected(key, 10, true));
    assert!(!selected(0x077e9145, 255, false));
}

#[test]
fn observed_car_retains_station_and_local_flag_through_power_cycle() {
    let states = [false, true, false].map(|car_on| {
        State::Car {
            has_radio: true,
            retuning: false,
            station: 4_013_016_036,
            index: 10,
            local_on: false,
            car_on,
        }
        .selected()
    });
    assert_eq!(states, [false, false, false]);
}

fn speaker_gain(distance: f32) -> Option<u8> {
    if !(0.0..40.0).contains(&distance) {
        return None;
    }
    Some(((40.0 - distance) * 100.0 / 38.0).round().clamp(1.0, 100.0) as u8)
}

#[test]
fn speakers_fade_to_silence() {
    assert_eq!(speaker_gain(0.0), Some(100));
    assert_eq!(speaker_gain(21.0), Some(50));
    assert_eq!(speaker_gain(40.0), None);
    assert_eq!(speaker_gain(f32::NAN), None);
}
