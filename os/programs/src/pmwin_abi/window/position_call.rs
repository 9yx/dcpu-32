//! Same-process results of synchronous positioning callbacks.
extern crate alloc;

use alloc::vec::Vec;
use dcpu32_win_user::pmwin::{Thread, WindowPos};

use super::{collect_saved_positions, current_window_position, frame::owner::transport, prepare_position,
    PreparedPosition, PositionScope, WINDOWS};
use crate::pmwin_abi::wire;

pub(super) enum PositionResult {
    Prepared(PreparedPosition),
    Saved(Option<Vec<WindowPos>>),
}

pub(super) struct PendingPosition {
    ticket: u32,
    window: u32,
    result: Option<PositionResult>,
}

struct PositionTicket(u32);

impl PositionTicket {
    fn new(window: u32) -> Option<Self> {
        WINDOWS.with_table(|table| {
            table.position_calls.try_reserve(1).ok()?;
            table.last_position_call = table.last_position_call.checked_add(1)?;
            let ticket = table.last_position_call;
            table.position_calls.push(PendingPosition { ticket, window, result: None });
            Some(Self(ticket))
        }).flatten()
    }

    fn result(&self) -> Option<PositionResult> {
        WINDOWS.with_table(|table| {
            table.position_calls.iter_mut().find(|call| call.ticket == self.0)?.result.take()
        }).flatten()
    }
}

impl Drop for PositionTicket {
    fn drop(&mut self) {
        WINDOWS.with_table(|table| {
            if let Some(slot) = table.position_calls.iter().position(|call| call.ticket == self.0) {
                table.position_calls.swap_remove(slot);
            }
        });
    }
}

fn invoke(thread: &mut Thread<'_>, position: WindowPos, operation: u32) -> Option<PositionResult> {
    let ticket = PositionTicket::new(position.window)?;
    let mut records = [position, WindowPos { window: ticket.0, ..WindowPos::default() }];
    if transport::call(thread, 0, position.window, operation, &mut records)? == 0 { return None; }
    ticket.result()
}

pub(super) fn prepare(thread: &mut Thread<'_>, request: WindowPos) -> Option<PreparedPosition> {
    let PositionResult::Prepared(prepared) = invoke(thread, request, wire::PREPARE_WINDOW_POSITION)? else { return None; };
    Some(prepared)
}

pub(super) fn collect(thread: &mut Thread<'_>, position: WindowPos) -> Result<Option<Vec<WindowPos>>, ()> {
    let PositionResult::Saved(saved) = invoke(thread, position, wire::COLLECT_WINDOW_POSITIONS).ok_or(())?
    else { return Err(()); };
    Ok(saved)
}

pub(in crate::pmwin_abi) fn dispatch(
    thread: &mut Thread<'_>, hwnd: u32, operation: u32, mut position: WindowPos, ticket: u32,
) -> usize {
    if thread.window_proc(hwnd).is_none() { return 0; }
    let pending = WINDOWS.with_table(|table| table.position_calls.iter().any(|call| {
        call.ticket == ticket && call.window == hwnd && call.result.is_none()
    }));
    if pending != Some(true) { return 0; }
    position.window = hwnd;
    let result = if operation == wire::PREPARE_WINDOW_POSITION {
        current_window_position(thread, hwnd)
            .and_then(|previous| prepare_position(thread, &position, previous, PositionScope::Local))
            .map(PositionResult::Prepared)
    } else {
        collect_saved_positions(thread, position).ok().map(PositionResult::Saved)
    };
    let Some(result) = result else { return 0; };
    WINDOWS.with_table(|table| {
        if let Some(call) = table.position_calls.iter_mut().find(|call| {
            call.ticket == ticket && call.window == hwnd && call.result.is_none()
        }) {
            call.result = Some(result);
            1
        } else {
            0
        }
    }).unwrap_or(0)
}
