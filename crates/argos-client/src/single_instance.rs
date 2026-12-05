//! Um cliente por vez em cada sessão do Windows (T10).
//!
//! Usa um mutex com nome no namespace `Local\`, que vale por sessão de login: um
//! ARGOS por aluno logado. O primeiro processo pega o mutex e fica com ele até
//! terminar; o segundo tenta pegar sem esperar, não consegue e encerra.
//!
//! A posse é conferida com `WaitForSingleObject(.., 0)` em vez do `GetLastError`
//! logo depois do `CreateMutexW`, que no teste não acusou o mutex já existente.
//! Se o primeiro processo cair, o Windows marca o mutex como abandonado e o
//! próximo cliente assume normalmente.

use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0};
use windows::Win32::System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject};
use windows::core::{PCWSTR, w};

/// Prova de que este é o único cliente rodando. Mantenha viva até o fim do `main`,
/// na mesma thread que a criou (a dona do mutex).
pub struct SingleInstance(HANDLE);

impl SingleInstance {
    /// `Ok(Some(_))` se este é o primeiro cliente; `Ok(None)` se já há outro rodando.
    pub fn acquire() -> windows::core::Result<Option<Self>> {
        Self::acquire_named(w!(r"Local\ARGOS-cliente"))
    }

    fn acquire_named(name: PCWSTR) -> windows::core::Result<Option<Self>> {
        // SAFETY: `name` aponta para texto UTF-16 válido; sem atributos de segurança.
        let handle = unsafe { CreateMutexW(None, false, name) }?;
        // SAFETY: `handle` é válido; espera zero só tenta pegar a posse.
        let wait = unsafe { WaitForSingleObject(handle, 0) };
        if wait == WAIT_OBJECT_0 || wait == WAIT_ABANDONED {
            return Ok(Some(Self(handle)));
        }
        // WAIT_TIMEOUT: outro cliente é o dono.
        // SAFETY: `handle` veio do CreateMutexW acima e não é usado depois.
        unsafe {
            let _ = CloseHandle(handle);
        }
        Ok(None)
    }
}

impl Drop for SingleInstance {
    fn drop(&mut self) {
        // SAFETY: este processo é o dono do mutex; o handle é fechado uma vez só.
        unsafe {
            let _ = ReleaseMutex(self.0);
            let _ = CloseHandle(self.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use windows::core::HSTRING;

    use super::*;

    /// Nome único por teste, para não esbarrar num cliente aberto na máquina.
    fn name(test: &str) -> HSTRING {
        HSTRING::from(format!(r"Local\ARGOS-teste-{test}-{}", std::process::id()))
    }

    fn try_acquire_from_another_thread(name: &HSTRING) -> bool {
        let name = name.clone();
        std::thread::spawn(move || {
            SingleInstance::acquire_named(PCWSTR(name.as_ptr()))
                .unwrap()
                .is_some()
        })
        .join()
        .unwrap()
    }

    #[test]
    fn second_client_is_refused_while_the_first_runs() {
        let name = name("segundo");
        let first = SingleInstance::acquire_named(PCWSTR(name.as_ptr())).unwrap();
        assert!(first.is_some());

        assert!(!try_acquire_from_another_thread(&name));
    }

    #[test]
    fn a_new_client_starts_after_the_first_closes() {
        let name = name("depois");
        let first = SingleInstance::acquire_named(PCWSTR(name.as_ptr())).unwrap();
        drop(first);

        assert!(try_acquire_from_another_thread(&name));
    }
}
