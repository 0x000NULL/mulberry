use super::*;

fn decode(stream: &[u8], n: usize) -> Vec<u8> {
    let mut d = Decompressor::default();
    let mut fetch = |a: u32| stream.get(a as usize).copied().unwrap_or(0);
    d.init(0, &mut fetch);
    (0..n).map(|_| d.next_byte(&mut fetch)).collect()
}

#[test]
fn zero_stream_is_all_most_probable_symbols() {
    // A zero bit in the codeword position means "a run of MPS without an LPS"; every context
    // starts with MPS 0, so an all-zero stream decodes to zeros in every mode.
    for header in [0x00u8, 0x40, 0x80, 0xC0, 0x10, 0x20, 0x30] {
        let mut s = vec![0u8; 64];
        s[0] = header;
        assert!(decode(&s, 256).iter().all(|&b| b == 0), "header {header:02x}");
    }
}

#[test]
fn deterministic_and_nonzero() {
    let s: Vec<u8> = (0..512u32).map(|i| (i.wrapping_mul(97) ^ 0x5A) as u8).collect();
    let a = decode(&s, 128);
    assert_eq!(a, decode(&s, 128));
    assert!(a.iter().any(|&x| x != 0));
}

#[test]
fn lps_flips_the_bit() {
    // A codeword with its top bit set ends a run with an LPS: in state 0 the context's MPS
    // flips, so an all-ones stream yields set bits.
    let mut s = vec![0xFFu8; 64];
    s[0] = 0x0F; // 2 bpp, context bits 01C0/0001, data nibble 1111
    let out = decode(&s, 16);
    assert!(out.iter().any(|&b| b != 0), "{out:02x?}");
}

#[test]
fn registers_and_banking() {
    let mut c = Sdd1::new();
    let rom: Vec<u8> = (0..0x60_0000u32).map(|i| (i >> 20) as u8).collect();
    assert_eq!(c.read(0xC0_0000, &rom), Some(0));
    assert_eq!(c.read(0xF0_0000, &rom), Some(3));
    assert!(c.write(0x00_4807, 5));
    assert_eq!(c.read(0xF0_0000, &rom), Some(5));
    assert_eq!(c.read(0x00_4807, &rom), Some(5));
    // LoROM-style low 2 MiB.
    assert_eq!(c.read(0x00_8000, &rom), Some(0));
    assert_eq!(c.read(0x3F_8000, &rom), Some(1));
}

#[test]
fn dma_enable2_clears_at_dma_end() {
    let mut c = Sdd1::new();
    c.write(0x00_4800, 0x01);
    c.write(0x00_4801, 0x01);
    let rom = vec![0u8; 0x10_0000];
    c.set_dma(Some(0));
    assert_eq!(c.read(0xC0_0000, &rom), Some(0)); // decompressed (a zero stream)
    c.set_dma(None);
    c.dma_end(0);
    assert_eq!(c.read(0x00_4801, &rom), Some(0));
    assert_eq!(c.read(0x00_4800, &rom), Some(1));
}
