//! Modo Dispositivos no Windows (SPEC-009, 7.5): saídas de vídeo ativas e unidades
//! de armazenamento ligadas por fora.
//!
//! Da unidade só se lê a letra, o tipo e por onde ela está ligada. Rótulo, número
//! de série, tamanho e conteúdo não são lidos.

use std::os::windows::io::AsRawHandle;
use std::{collections::HashMap, fs::OpenOptions, os::windows::fs::OpenOptionsExt};

use windows::Win32::Devices::Display::{
    DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO, GetDisplayConfigBufferSizes,
    QDC_ONLY_ACTIVE_PATHS, QueryDisplayConfig,
};
use windows::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS, HANDLE};
use windows::Win32::Storage::FileSystem::{
    BusType1394, BusTypeMmc, BusTypeSd, BusTypeUsb, GetDriveTypeW, GetLogicalDrives,
};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::{
    IOCTL_STORAGE_QUERY_PROPERTY, PropertyStandardQuery, STORAGE_DEVICE_DESCRIPTOR,
    STORAGE_PROPERTY_QUERY, StorageDeviceProperty,
};
use windows::Win32::System::SystemInformation::GetSystemWindowsDirectoryW;
use windows::Win32::System::WindowsProgramming::{DRIVE_FIXED, DRIVE_REMOVABLE};
use windows::core::HSTRING;

use crate::{DevicesSeen, DriveBusSeen, DriveSeen};

/// Compartilhamento total: a consulta não impede ninguém de usar a unidade.
const SHARE_ALL: u32 = 0x7;

/// Saídas de vídeo ativas na configuração do Windows. A tela duplicada conta: são
/// duas saídas com a mesma imagem.
fn monitors() -> Option<u32> {
    // A configuração pode mudar entre a pergunta do tamanho e a leitura.
    for _ in 0..3 {
        let (mut paths, mut modes) = (0u32, 0u32);
        // SAFETY: os dois destinos vivem durante a chamada.
        let sized =
            unsafe { GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut paths, &mut modes) };
        if sized != ERROR_SUCCESS {
            return None;
        }
        let mut path_list = vec![DISPLAYCONFIG_PATH_INFO::default(); paths as usize];
        let mut mode_list = vec![DISPLAYCONFIG_MODE_INFO::default(); modes as usize];
        // SAFETY: as listas têm os tamanhos informados e vivem durante a chamada.
        let read = unsafe {
            QueryDisplayConfig(
                QDC_ONLY_ACTIVE_PATHS,
                &mut paths,
                path_list.as_mut_ptr(),
                &mut modes,
                mode_list.as_mut_ptr(),
                None,
            )
        };
        if read == ERROR_SUCCESS {
            return Some(paths);
        }
        if read != ERROR_INSUFFICIENT_BUFFER {
            return None;
        }
    }
    None
}

/// Letra da unidade em que o Windows está instalado.
fn system_letter() -> Option<char> {
    let mut path = [0u16; 260];
    // SAFETY: o buffer vive durante a chamada.
    let length = unsafe { GetSystemWindowsDirectoryW(Some(&mut path)) } as usize;
    let first = char::from_u32(u32::from(*path.get(..length)?.first()?))?;
    first
        .is_ascii_alphabetic()
        .then(|| first.to_ascii_uppercase())
}

/// Por onde a unidade está ligada. A consulta não lê o conteúdo nem exige privilégio.
fn bus(letter: char) -> Option<DriveBusSeen> {
    // Sem direito de leitura nem de escrita: só perguntas ao dispositivo.
    let volume = OpenOptions::new()
        .access_mode(0)
        .share_mode(SHARE_ALL)
        .open(format!(r"\\.\{letter}:"))
        .ok()?;
    let query = STORAGE_PROPERTY_QUERY {
        PropertyId: StorageDeviceProperty,
        QueryType: PropertyStandardQuery,
        ..STORAGE_PROPERTY_QUERY::default()
    };
    // Espaço alinhado para o cabeçalho da resposta; os textos que vêm depois não são usados.
    let mut answer = [0u64; 128];
    let mut returned = 0u32;
    // SAFETY: a pergunta e a resposta têm os tamanhos informados e vivem durante a
    // chamada; o identificador pertence a `volume`, que continua aberto.
    unsafe {
        DeviceIoControl(
            HANDLE(volume.as_raw_handle()),
            IOCTL_STORAGE_QUERY_PROPERTY,
            Some((&raw const query).cast()),
            size_of::<STORAGE_PROPERTY_QUERY>() as u32,
            Some(answer.as_mut_ptr().cast()),
            size_of_val(&answer) as u32,
            Some(&mut returned),
            None,
        )
    }
    .ok()?;
    if (returned as usize) < size_of::<STORAGE_DEVICE_DESCRIPTOR>() {
        return None;
    }
    // SAFETY: o sistema preencheu ao menos o cabeçalho, e `answer` é alinhado a 8 bytes.
    let descriptor = unsafe { &*answer.as_ptr().cast::<STORAGE_DEVICE_DESCRIPTOR>() };
    Some(match descriptor.BusType {
        kind if kind == BusTypeUsb => DriveBusSeen::Usb,
        kind if kind == BusTypeSd || kind == BusTypeMmc => DriveBusSeen::Sd,
        kind if kind == BusType1394 => DriveBusSeen::Other,
        // Ligação interna (SATA, NVMe...): não é unidade externa.
        _ => return None,
    })
}

/// Classifica a unidade: removível, disco fixo ligado por fora ou nenhuma das duas.
fn external(letter: char, system: Option<char>) -> Option<DriveSeen> {
    // Computador com armazenamento interno em cartão: o disco do sistema não é externo.
    if Some(letter) == system {
        return None;
    }
    let root = HSTRING::from(format!(r"{letter}:\"));
    // SAFETY: `root` termina em nulo e vive durante a chamada, que não acessa a mídia.
    match unsafe { GetDriveTypeW(&root) } {
        DRIVE_REMOVABLE => Some(DriveSeen {
            letter,
            removable: true,
            bus: bus(letter).unwrap_or(DriveBusSeen::Other),
        }),
        DRIVE_FIXED => bus(letter).map(|bus| DriveSeen {
            letter,
            removable: false,
            bus,
        }),
        _ => None,
    }
}

/// Lembra a classificação de cada letra: o tipo só é perguntado para letra nova.
#[derive(Default)]
pub(crate) struct Devices {
    drives: HashMap<char, Option<DriveSeen>>,
    system: Option<Option<char>>,
}

impl Devices {
    pub(crate) fn read(&mut self) -> DevicesSeen {
        DevicesSeen {
            monitors: monitors(),
            drives: self.drives(),
        }
    }

    fn drives(&mut self) -> Option<Vec<DriveSeen>> {
        // SAFETY: sem argumentos; devolve um bit por letra em uso.
        let mask = unsafe { GetLogicalDrives() };
        if mask == 0 {
            return None;
        }
        let system = *self.system.get_or_insert_with(system_letter);
        let letters: Vec<char> = ('A'..='Z')
            .enumerate()
            .filter(|(bit, _)| mask & (1u32 << bit) != 0)
            .map(|(_, letter)| letter)
            .collect();
        // A letra que sumiu sai: se voltar, pode ser outra unidade.
        self.drives.retain(|letter, _| letters.contains(letter));
        let mut connected = Vec::new();
        for letter in letters {
            let drive = *self
                .drives
                .entry(letter)
                .or_insert_with(|| external(letter, system));
            connected.extend(drive);
        }
        Some(connected)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_reading_keeps_its_shape_on_this_machine() {
        let mut devices = Devices::default();
        let seen = devices.read();
        // Máquina de teste sem tela ligada devolve zero ou nada; nunca um absurdo.
        assert!(seen.monitors.is_none_or(|count| count <= 64));
        let drives = seen.drives.unwrap();
        let system = system_letter().unwrap();
        for drive in &drives {
            assert!(drive.letter.is_ascii_uppercase());
            assert_ne!(drive.letter, system);
        }
        // A segunda leitura usa o que já foi classificado e dá o mesmo resultado.
        assert_eq!(devices.read().drives.unwrap(), drives);
    }

    #[test]
    fn system_drive_is_never_external() {
        let system = system_letter().unwrap();
        assert_eq!(external(system, Some(system)), None);
        // Letra sem unidade: nem removível nem disco.
        // SAFETY: sem argumentos.
        let mask = unsafe { GetLogicalDrives() };
        let unused = ('A'..='Z')
            .rev()
            .find(|letter| mask & (1u32 << (*letter as u32 - 'A' as u32)) == 0)
            .unwrap();
        assert_eq!(external(unused, Some(system)), None);
        assert_eq!(bus(unused), None);
    }
}
