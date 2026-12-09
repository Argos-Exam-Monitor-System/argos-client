//! Modo Integridade no Windows (SPEC-009, 7.3): depurador neste processo, sessão
//! bloqueada, relógio e fuso. São consultas de estado, baratas, sem privilégio de
//! administrador.

use std::time::{SystemTime, UNIX_EPOCH};

use windows::Win32::System::Diagnostics::Debug::{CheckRemoteDebuggerPresent, IsDebuggerPresent};
use windows::Win32::System::RemoteDesktop::{
    WTS_CURRENT_SESSION, WTS_SESSIONSTATE_LOCK, WTS_SESSIONSTATE_UNLOCK, WTSFreeMemory, WTSINFOEXW,
    WTSQuerySessionInformationW, WTSSessionInfoEx,
};
use windows::Win32::System::Threading::GetCurrentProcess;
use windows::Win32::System::Time::{
    DYNAMIC_TIME_ZONE_INFORMATION, GetDynamicTimeZoneInformation, TIME_ZONE_ID_INVALID,
};
use windows::core::{BOOL, PWSTR};

use crate::{IntegritySeen, TimeZoneSeen};

/// Respostas do Windows sobre a época do ano em vigor no fuso.
const STANDARD_TIME: u32 = 1;
const DAYLIGHT_TIME: u32 = 2;

pub(crate) fn read() -> IntegritySeen {
    IntegritySeen {
        debugger: Some(debugger()),
        locked: locked(),
        wall_ms: wall_ms(),
        time_zone: time_zone(),
    }
}

/// Depurador ligado a este processo, por dentro ou por outro processo.
fn debugger() -> bool {
    // SAFETY: sem argumentos; só lê um campo do próprio processo.
    if unsafe { IsDebuggerPresent() }.as_bool() {
        return true;
    }
    let mut present = BOOL(0);
    // SAFETY: o pseudo-identificador do próprio processo é sempre válido e
    // `present` vive durante a chamada.
    unsafe { CheckRemoteDebuggerPresent(GetCurrentProcess(), &mut present) }.is_ok()
        && present.as_bool()
}

/// Estado de bloqueio da sessão em que o cliente roda.
fn locked() -> Option<bool> {
    let mut buffer = PWSTR::null();
    let mut bytes = 0u32;
    // SAFETY: os dois destinos vivem durante a chamada; o buffer devolvido é
    // liberado logo abaixo.
    unsafe {
        WTSQuerySessionInformationW(
            None,
            WTS_CURRENT_SESSION,
            WTSSessionInfoEx,
            &mut buffer,
            &mut bytes,
        )
    }
    .ok()?;
    if buffer.is_null() {
        return None;
    }
    let flags = if bytes as usize >= size_of::<WTSINFOEXW>() {
        // SAFETY: o sistema devolveu ao menos uma `WTSINFOEXW`, que ele alinha.
        let info = unsafe { &*buffer.0.cast::<WTSINFOEXW>() };
        // SAFETY: a união cabe inteira no que foi devolvido; o valor só é usado
        // quando o nível é 1, que é o que ela guarda nesse caso.
        (info.Level == 1).then_some(unsafe { info.Data.WTSInfoExLevel1.SessionFlags })
    } else {
        None
    };
    // SAFETY: `buffer` veio da consulta acima e não é usado depois.
    unsafe { WTSFreeMemory(buffer.0.cast()) };
    match u32::try_from(flags?).ok()? {
        WTS_SESSIONSTATE_LOCK => Some(true),
        WTS_SESSIONSTATE_UNLOCK => Some(false),
        _ => None,
    }
}

fn wall_ms() -> Option<i64> {
    let elapsed = SystemTime::now().duration_since(UNIX_EPOCH).ok()?;
    i64::try_from(elapsed.as_millis()).ok()
}

fn time_zone() -> Option<TimeZoneSeen> {
    let mut zone = DYNAMIC_TIME_ZONE_INFORMATION::default();
    // SAFETY: `zone` vive durante a chamada.
    let season = unsafe { GetDynamicTimeZoneInformation(&mut zone) };
    if season == TIME_ZONE_ID_INVALID {
        return None;
    }
    let end = zone
        .TimeZoneKeyName
        .iter()
        .position(|unit| *unit == 0)
        .unwrap_or(zone.TimeZoneKeyName.len());
    let id = String::from_utf16_lossy(&zone.TimeZoneKeyName[..end]);
    if id.is_empty() {
        return None;
    }
    // O Windows guarda quanto somar à hora local para chegar a Greenwich.
    let bias = zone.Bias
        + match season {
            STANDARD_TIME => zone.StandardBias,
            DAYLIGHT_TIME => zone.DaylightBias,
            _ => 0,
        };
    Some(TimeZoneSeen {
        id,
        offset_minutes: -bias,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integrity_reading_has_every_signal_on_this_machine() {
        let seen = read();
        // Os testes rodam sem depurador e numa sessão desbloqueada ou sem sessão
        // interativa; aqui só se confere que o Windows respondeu.
        assert!(seen.debugger.is_some());
        let wall = seen.wall_ms.unwrap();
        assert!(wall > 1_700_000_000_000);
        let zone = seen.time_zone.unwrap();
        assert!(!zone.id.is_empty());
        // Nenhum fuso passa de 14 horas de Greenwich.
        assert!(zone.offset_minutes.abs() <= 14 * 60);
    }

    #[test]
    fn two_readings_in_a_row_agree() {
        let first = read();
        let second = read();
        assert_eq!(first.debugger, second.debugger);
        assert_eq!(first.locked, second.locked);
        assert_eq!(first.time_zone, second.time_zone);
        assert!(second.wall_ms >= first.wall_ms);
    }
}
