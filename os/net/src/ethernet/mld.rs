use smoltcp::wire::{
    EthernetFrame, EthernetProtocol, Icmpv6Message, Icmpv6Packet, IpProtocol, Ipv6Address,
    Ipv6Packet, MldAddressRecord, MldRecordType,
};

const MLD_ROUTERS: Ipv6Address = Ipv6Address::new(0xff02, 0, 0, 0, 0, 0, 0, 0x16);

/// smoltcp 0.14 swaps the INCLUDE and EXCLUDE transitions for any-source membership.
/// Correct its single-record state-change reports before sending them to MLDv2 routers.
pub(super) fn correct_filter_transition(frame: &mut [u8]) {
    let Ok(mut ethernet) = EthernetFrame::new_checked(frame) else { return; };
    if ethernet.ethertype() != EthernetProtocol::Ipv6 {
        return;
    }
    let Ok(mut ip) = Ipv6Packet::new_checked(ethernet.payload_mut()) else { return; };
    if ip.next_header() != IpProtocol::HopByHop || ip.hop_limit() != 1 || ip.dst_addr() != MLD_ROUTERS {
        return;
    }
    let source = ip.src_addr();
    let payload = ip.payload_mut();
    // The dependency emits one eight-byte Hop-by-Hop header carrying Router Alert.
    let [58, 0, _, _, _, _, _, _, report @ ..] = payload else { return; };
    if report.len() != 28 || report[6..8] != [0, 1] {
        return;
    }
    let Ok(mut icmp) = Icmpv6Packet::new_checked(report) else { return; };
    if icmp.msg_type() != Icmpv6Message::MldReport {
        return;
    }
    let Ok(mut record) = MldAddressRecord::new_checked(icmp.payload_mut()) else { return; };
    if record.aux_data_len() != 0 || record.num_srcs() != 0 {
        return;
    }
    let corrected = match record.record_type() {
        MldRecordType::ChangeToInclude => MldRecordType::ChangeToExclude,
        MldRecordType::ChangeToExclude => MldRecordType::ChangeToInclude,
        _ => return,
    };
    record.set_record_type(corrected);
    icmp.fill_checksum(&source, &MLD_ROUTERS);
}
