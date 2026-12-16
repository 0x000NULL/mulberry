//! The SMP's 64-byte boot ROM at $FFC0-$FFFF, written for Mulberry.
//!
//! The console's IPL ROM is not dumped or embedded here. This is Mulberry's own replacement:
//! an SPC700 program written from the documented *protocol* (fullsnes "SNES APU Boot ROM",
//! SNESdev Wiki "Booting the SPC700"), hand-assembled below. It is not byte-identical to
//! Nintendo's code, and doesn't need to be: games only talk to it through the four ports.
//! It does what the documentation says the boot ROM does:
//!
//! 1. SP = $EF, zero page $00-$EF cleared.
//! 2. Ports 0/1 read $AA/$BB ("ready").
//! 3. Wait for the CPU's kick: port 0 = $CC.
//! 4. Command: address in ports 2-3; port 1 = 0 means "jump there", non-zero means "a block
//!    follows". The kick value is echoed on port 0.
//! 5. Block: for byte i the CPU writes the data to port 1 and i (mod 256) to port 0; the SMP
//!    stores it at address+i and echoes i. A port 0 value *ahead* of the expected index
//!    (the CPU's "last index + 2" convention) is the next command.
//!
//! The ROM is visible while $F1 bit 7 is set (it is at reset); the RAM underneath is always
//! written.

/// Byte-for-byte, with addresses.
pub const IPL: [u8; 64] = [
    // FFC0  MOV X,#$EF        ; top of the zero page to clear, and the stack pointer
    0xCD, 0xEF,
    // FFC2  MOV SP,X
    0xBD,
    // FFC3  MOV A,#$00
    0xE8, 0x00,
    // FFC5  clr: MOV (X),A    ; $EF down to $01 ($00-$01 hold the address pointer)
    0xC6,
    // FFC6  DEC X
    0x1D,
    // FFC7  BNE clr
    0xD0, 0xFC,
    // FFC9  MOV $F4,#$AA      ; ready signature
    0x8F, 0xAA, 0xF4,
    // FFCC  MOV $F5,#$BB
    0x8F, 0xBB, 0xF5,
    // FFCF  wait: CMP $F4,#$CC
    0x78, 0xCC, 0xF4,
    // FFD2  BNE wait
    0xD0, 0xFB,
    // FFD4  cmd: MOVW YA,$F6  ; destination / entry address from ports 2-3
    0xBA, 0xF6,
    // FFD6  MOVW $00,YA
    0xDA, 0x00,
    // FFD8  MOV Y,$F4         ; the kick value
    0xEB, 0xF4,
    // FFDA  MOV A,$F5         ; port 1: zero = execute, else a block follows (sets Z)
    0xE4, 0xF5,
    // FFDC  MOV $F4,Y         ; echo the kick (MOV to memory leaves the flags alone)
    0xCB, 0xF4,
    // FFDE  BEQ exec
    0xF0, 0x19,
    // FFE0  MOV Y,#$00        ; byte index
    0x8D, 0x00,
    // FFE2  blk: CMP Y,$F4    ; the block's first byte arrives with index 0
    0x7E, 0xF4,
    // FFE4  BNE blk
    0xD0, 0xFC,
    // FFE6  got: MOV A,$F5    ; data byte
    0xE4, 0xF5,
    // FFE8  MOV $F4,Y         ; echo its index
    0xCB, 0xF4,
    // FFEA  MOV [$00]+Y,A
    0xD7, 0x00,
    // FFEC  INC Y
    0xFC,
    // FFED  BNE next
    0xD0, 0x02,
    // FFEF  INC $01           ; 256 bytes done: next page
    0xAB, 0x01,
    // FFF1  next: CMP Y,$F4   ; Y - port0: zero = the next byte, positive = not yet
    0x7E, 0xF4,
    // FFF3  BEQ got
    0xF0, 0xF1,
    // FFF5  BPL next
    0x10, 0xFA,
    // FFF7  BRA cmd           ; port 0 ran ahead of the index: a new command
    0x2F, 0xDB,
    // FFF9  exec: MOV X,A     ; A = 0: enter with A = X = Y = 0, as documented
    0x5D,
    // FFFA  MOV Y,A
    0xFD,
    // FFFB  JMP [$0000+X]     ; to the address the command gave
    0x1F, 0x00, 0x00,
    // FFFE  reset vector -> FFC0
    0xC0, 0xFF,
];
