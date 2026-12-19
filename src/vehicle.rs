//! Read-only radio queries for title 1.0.2.1. Called only on the script thread.
use pengvin_mod::hooks::Natives;

pub struct Vehicle {
    api: Natives,
    player: u64,
    vehicle: u64,
    seated: u64,
    radio: u64,
    retuning: u64,
    station: u64,
    index: u64,
    local_power: u64,
    car_power: u64,
    paused: u64,
    frame_time: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Disabled,
    WaitingForPlayer,
    Paused,
    OnFoot,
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
    pub fn selected(self) -> bool {
        matches!(self,Self::Car{has_radio:true,retuning:false,station:crate::station::STATION_KEY,index,car_on:true,..}
            if index==crate::station::STOCK_UNLOCKED as u32)
    }
}

impl Vehicle {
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
            car_power: find("AUDIO::_GET_ENTITY_RADIO_IS_ON")?,
            paused: find("MISC::_GET_PAUSE_STATE_FLAGS")?,
            frame_time: find("MISC::GET_FRAME_TIME")?,
        })
    }

    pub fn sample(&self) -> State {
        self.read().unwrap_or_else(State::Failed)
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
            if self.api.call::<1>(self.seated, &ped).ok_or("seated")?[0] as u8 == 0 {
                return Ok(State::OnFoot);
            }
            let [lo, hi] = self
                .api
                .call::<2>(self.vehicle, &[ped[0], ped[1], 0])
                .ok_or("vehicle")?;
            if [lo, hi] == [0; 2] {
                return Err("empty seated vehicle");
            }
            let car_on = self
                .api
                .call::<1>(self.car_power, &[lo, hi, 0])
                .ok_or("car power")?[0] as u8
                != 0;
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
                has_radio: scalar(self.radio, "vehicle radio")? as u8 != 0,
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
