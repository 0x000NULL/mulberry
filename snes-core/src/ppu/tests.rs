use super::*;

#[test]
fn vram_port_increments_after_high_byte() {
    let mut p = Ppu::new(Region::Ntsc);
    p.write(0x15, 0x80);
    p.write(0x16, 0x00);
    p.write(0x17, 0x10);
    p.write(0x18, 0x34);
    p.write(0x19, 0x12);
    p.write(0x18, 0x78);
    p.write(0x19, 0x56);
    assert_eq!(p.vram[0x1000], 0x1234);
    assert_eq!(p.vram[0x1001], 0x5678);
}

#[test]
fn vram_locked_during_active_display() {
    let mut p = Ppu::new(Region::Ntsc);
    p.forced_blank = false;
    p.in_vblank = false;
    p.write(0x18, 0x34);
    p.write(0x19, 0x12);
    assert_eq!(p.vram[0], 0);
}

#[test]
fn cgram_latch() {
    let mut p = Ppu::new(Region::Ntsc);
    p.write(0x21, 5);
    p.write(0x22, 0xFF);
    p.write(0x22, 0xFF);
    assert_eq!(p.cgram[5], 0x7FFF);
    p.write(0x21, 5);
    assert_eq!(p.read(0x3B, 0), 0xFF);
    assert_eq!(p.read(0x3B, 0) & 0x7F, 0x7F);
}

#[test]
fn bg_scroll_latch() {
    let mut p = Ppu::new(Region::Ntsc);
    p.write(0x0D, 0x23);
    p.write(0x0D, 0x01);
    assert_eq!(p.bg[0].hofs, 0x123);
    p.write(0x0E, 0xFF);
    p.write(0x0E, 0x03);
    assert_eq!(p.bg[0].vofs, 0x3FF);
}

#[test]
fn mode7_multiply() {
    let mut p = Ppu::new(Region::Ntsc);
    p.write(0x1B, 0x00);
    p.write(0x1B, 0x10); // M7A = $1000
    p.write(0x1C, 0xFE); // last byte to M7B = -2
    let lo = p.read(0x34, 0) as i32;
    let mid = p.read(0x35, 0) as i32;
    let hi = p.read(0x36, 0) as i32;
    let r = ((hi << 16) | (mid << 8) | lo) << 8 >> 8;
    assert_eq!(r, -0x2000);
}
