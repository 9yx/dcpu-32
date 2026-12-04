use smoltcp::wire::{IpProtocol, Ipv4Packet};

const ETHERNET_HEADER: usize = 14;
const IPV4_HEADER: usize = 20;
const IGMP_HEADER: usize = 8;
const ROUTER_ALERT: [u8; 4] = [0x94, 4, 0, 0];

pub(super) fn add_router_alert(frame: &mut [u8], length: usize) -> usize {
    let payload = ETHERNET_HEADER + IPV4_HEADER;
    let extended = length + ROUTER_ALERT.len();
    // smoltcp 0.14 emits IGMPv2 reports and leaves without the RFC 2236 option.
    if length != payload + IGMP_HEADER || extended > frame.len()
        || frame[12..14] != [0x08, 0x00] || frame[ETHERNET_HEADER] != 0x45
        || frame[ETHERNET_HEADER + 9] != u8::from(IpProtocol::Igmp)
        || !matches!(frame[payload], 0x16 | 0x17)
    {
        return length;
    }

    frame.copy_within(payload..length, payload + ROUTER_ALERT.len());
    frame[payload..payload + ROUTER_ALERT.len()].copy_from_slice(&ROUTER_ALERT);
    let mut packet = Ipv4Packet::new_unchecked(&mut frame[ETHERNET_HEADER..extended]);
    packet.set_header_len((IPV4_HEADER + ROUTER_ALERT.len()) as u8);
    packet.set_total_len((extended - ETHERNET_HEADER) as u16);
    packet.fill_checksum();
    extended
}
