//! Save states (feature `savestate`). Format: `STATE_MAGIC`, `STATE_VERSION` (u32 LE), bincode
//! 1.x of [`State`], then the CRC-32 of everything before it (u32 LE). A version mismatch is
//! refused, not migrated (as in Strawberry and Crabapple). The ROM image is never stored: the
//! state carries the image's CRC-32, which must match the live cartridge, and its SRAM.
//! Not stored: the frame buffers and the audio queue.

pub const STATE_MAGIC: &[u8; 4] = b"SNSS";
pub const STATE_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StateError {
    BadMagic,
    Version(u32),
    WrongGame,
    BadChecksum,
    Corrupt(String),
}

impl std::fmt::Display for StateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StateError::BadMagic => write!(f, "not a Mulberry save state"),
            StateError::Version(v) => write!(f, "save state version {v}, this build reads {STATE_VERSION}"),
            StateError::WrongGame => write!(f, "save state belongs to a different game"),
            StateError::BadChecksum => write!(f, "save state is damaged (checksum mismatch)"),
            StateError::Corrupt(e) => write!(f, "save state is corrupt: {e}"),
        }
    }
}

impl std::error::Error for StateError {}

#[cfg(feature = "savestate")]
#[derive(serde::Deserialize)]
struct State {
    rom_crc: u32,
    cpu: crate::cpu::Cpu,
    bus: crate::bus::Bus,
    sram: Vec<u8>,
    coproc: crate::coproc::Coproc,
}

#[cfg(feature = "savestate")]
#[derive(serde::Serialize)]
struct StateRef<'a> {
    rom_crc: u32,
    cpu: &'a crate::cpu::Cpu,
    bus: &'a crate::bus::Bus,
    sram: &'a [u8],
    coproc: &'a crate::coproc::Coproc,
}

#[cfg(feature = "savestate")]
impl crate::Snes {
    pub fn save_state(&self) -> Vec<u8> {
        let st = StateRef {
            rom_crc: self.rom_crc,
            cpu: &self.cpu,
            bus: &self.bus,
            sram: &self.bus.cart.sram,
            coproc: &self.bus.cart.coproc,
        };
        let mut out = Vec::with_capacity(256 * 1024);
        out.extend_from_slice(STATE_MAGIC);
        out.extend_from_slice(&STATE_VERSION.to_le_bytes());
        bincode::serialize_into(&mut out, &st).expect("save state serialisation");
        let crc = crate::crc32::crc32(&out);
        out.extend_from_slice(&crc.to_le_bytes());
        out
    }

    pub fn load_state(&mut self, data: &[u8]) -> Result<(), StateError> {
        if data.len() < 12 || &data[0..4] != STATE_MAGIC {
            return Err(StateError::BadMagic);
        }
        let ver = u32::from_le_bytes(data[4..8].try_into().unwrap());
        if ver != STATE_VERSION {
            return Err(StateError::Version(ver));
        }
        let (body, tail) = data.split_at(data.len() - 4);
        if crate::crc32::crc32(body) != u32::from_le_bytes(tail.try_into().unwrap()) {
            return Err(StateError::BadChecksum);
        }
        let st: State = bincode::deserialize(&body[8..]).map_err(|e| StateError::Corrupt(e.to_string()))?;
        if st.rom_crc != self.rom_crc {
            return Err(StateError::WrongGame);
        }
        let mut bus = st.bus;
        std::mem::swap(&mut bus.cart, &mut self.bus.cart);
        if bus.cart.sram.len() == st.sram.len() {
            bus.cart.sram.copy_from_slice(&st.sram);
        }
        bus.cart.coproc = st.coproc;
        // The finished frame isn't stored; keep showing the live one until the next V-blank.
        std::mem::swap(&mut bus.ppu.out, &mut self.bus.ppu.out);
        self.bus = bus;
        self.cpu = st.cpu;
        Ok(())
    }
}
