//! Host check against a real bootloader DTB. No MMIO or device connection.
#![allow(dead_code)]
mod topology;
#[path = "tb128fu/adreno.rs"]
mod adreno;
#[path = "tb128fu/process_ram.rs"]
mod process_ram;
#[path = "tb128fu/health.rs"]
mod health;
#[path = "tb128fu/battery.rs"]
mod battery;
#[path = "tb128fu/wires.rs"]
mod wires;
fn micros() -> u64 { unreachable!() }
#[path = "tb128fu/fdt.rs"]
mod fdt;

const BASE: usize = 0x5c000000;
const SIZE: usize = 0xf00000;
const WIDTH: usize = 1200;
const HEIGHT: usize = 2000;

fn pages(data: &[u8]) -> Vec<usize> {
    let (_, resources) = fdt::matches(data).expect("TB128FU boot FDT");
    let mut mapped = vec![];
    resources.pages(|base| mapped.push(base));
    mapped
}

fn break_property(data: &[u8], pattern: &[u8]) -> Vec<u8> {
    let mut bad = data.to_vec();
    let at = data.windows(pattern.len()).position(|v| v == pattern).unwrap();
    bad[at] ^= 1;
    bad
}

fn main() {
    use topology::{Board, detect};
    let data = std::fs::read(std::env::args_os().nth(1).unwrap()).unwrap();
    assert_eq!(detect(&data, Board::Lenovo), Some(8));
    assert_eq!(detect(&data, Board::Virt), None);
    assert_eq!(detect(&break_property(&data, b"arm,gic-v3\0"), Board::Lenovo), None);
    assert_eq!(detect(&data[..data.len()-1], Board::Lenovo), None);
    for (tree, expected) in [
        (data.clone(), vec![0x4a84000, 0x4a88000]),
        (break_property(&data, b"ti,bq27541\0"), vec![0x4a88000]),
        (break_property(&data, b"ti,bq2589x-1\0"), vec![0x4a84000]),
    ] {
        let mut mapped = vec![];
        fdt::matches(&tree).unwrap().1.buses.pages(|addr| mapped.push(addr));
        assert_eq!(mapped, expected);
    }
    for (tree, expected) in [
        (data.clone(), vec![0x504000, 0x505000, 0x506000, 0x507000]),
        (break_property(&data, b"qupv3_se1_i2c_active\0"), vec![0x506000, 0x507000]),
    ] {
        let mut mapped = vec![];
        let r = fdt::matches(&tree).unwrap().1;
        r.buses.pin_pages(r.routing, |addr| mapped.push(addr));
        assert_eq!(mapped, expected);
    }
    assert_eq!(pages(&data), [0x4410000, 0x4411000, 0xf521000, 0xf523000]);
    assert_eq!(pages(&break_property(&data, b"qcom,tsens24xx\0")), [0xf521000, 0xf523000]);
    assert_eq!(pages(&break_property(&data, b"qcom,cpufreq-hw\0")), [0x4410000, 0x4411000]);
    println!("TB128FU topology, read-only register ranges and negative FDT cases OK");
}
