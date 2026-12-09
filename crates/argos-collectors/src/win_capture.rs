//! Captura de todos os monitores no Windows (T25), numa imagem só: a área virtual
//! que junta as telas, como o RNF-28 e a `PT-PD-07` pedem.
//!
//! A captura usa o GDI (`BitBlt` com `CAPTUREBLT`), que pega também as janelas em
//! camadas. Janela marcada para ficar fora da captura sai preta, e é justamente o
//! alerta `window_hidden_from_capture` (T11).

use std::ffi::c_void;

use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, CreateCompatibleDC, CreateDIBSection,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, GdiFlush, GetDC, HGDIOBJ, ReleaseDC, SRCCOPY,
    SelectObject,
};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};

use crate::screenshot::Frame;

/// Maior área aceita: oito telas 4K lado a lado. Acima disso a leitura é recusada,
/// para não pedir memória sem limite.
const MAX_PIXELS: usize = 8 * 3840 * 2160;

/// Volta a consciência de DPI da thread ao sair, mesmo com retorno antecipado.
struct DpiScope(windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT);
impl Drop for DpiScope {
    fn drop(&mut self) {
        // SAFETY: devolve o contexto que a própria thread tinha antes.
        unsafe { SetThreadDpiAwarenessContext(self.0) };
    }
}

/// Tela inteira, com todos os monitores, em BGRA. `None` quando o Windows não
/// entrega a imagem (sessão bloqueada, área de trabalho segura).
pub(crate) fn capture() -> Option<Frame> {
    // Em pixels reais: sem isso, numa tela com escala, só parte dela seria lida.
    // SAFETY: muda só a thread atual; `DpiScope` restaura ao sair.
    let _dpi = DpiScope(unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)
    });
    // SAFETY: consultas sem ponteiros.
    let (left, top, width, height) = unsafe {
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        )
    };
    let columns = usize::try_from(width).ok().filter(|w| *w > 0)?;
    let rows = usize::try_from(height).ok().filter(|h| *h > 0)?;
    let pixels = columns.checked_mul(rows).filter(|p| *p <= MAX_PIXELS)?;

    // SAFETY: DC da tela inteira; liberado no fim desta função.
    let screen = unsafe { GetDC(None) };
    if screen.is_invalid() {
        return None;
    }
    // SAFETY: DC em memória compatível com a tela; apagado no fim.
    let memory = unsafe { CreateCompatibleDC(Some(screen)) };
    let frame = if memory.is_invalid() {
        None
    } else {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                // Altura negativa: linhas de cima para baixo.
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        // SAFETY: `info` descreve um bitmap de 32 bits; `bits` recebe o ponteiro para
        // os pixels, que pertencem ao bitmap e vivem até `DeleteObject`.
        let bitmap =
            unsafe { CreateDIBSection(Some(memory), &info, DIB_RGB_COLORS, &mut bits, None, 0) };
        let frame = bitmap.ok().and_then(|bitmap| {
            // SAFETY: o bitmap é selecionado no DC em memória e devolvido depois.
            let previous = unsafe { SelectObject(memory, HGDIOBJ::from(bitmap)) };
            // SAFETY: copia a área virtual da tela para o bitmap do mesmo tamanho.
            let copied = unsafe {
                BitBlt(
                    memory,
                    0,
                    0,
                    width,
                    height,
                    Some(screen),
                    left,
                    top,
                    SRCCOPY | CAPTUREBLT,
                )
            };
            // SAFETY: sem argumentos; termina o desenho pendente antes de ler os bits.
            let _ = unsafe { GdiFlush() };
            let frame = (copied.is_ok() && !bits.is_null()).then(|| {
                // SAFETY: o bitmap tem `pixels * 4` bytes, de 32 bits por pixel, e
                // continua vivo enquanto a cópia é feita.
                let raw = unsafe { std::slice::from_raw_parts(bits.cast::<u8>(), pixels * 4) };
                Frame {
                    width: width.unsigned_abs(),
                    height: height.unsigned_abs(),
                    bgra: raw.to_vec(),
                }
            });
            // SAFETY: devolve o objeto anterior e apaga o bitmap criado aqui.
            unsafe {
                SelectObject(memory, previous);
                let _ = DeleteObject(HGDIOBJ::from(bitmap));
            }
            frame
        });
        // SAFETY: DC criado nesta função.
        unsafe {
            let _ = DeleteDC(memory);
        }
        frame
    };
    // SAFETY: DC obtido por `GetDC(None)` nesta função.
    unsafe { ReleaseDC(None, screen) };
    frame
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_on_this_machine_has_the_size_of_the_virtual_screen() {
        // Só a forma: o conteúdo da tela desta máquina não é guardado nem impresso.
        let Some(frame) = capture() else {
            // Sem área de trabalho interativa (serviço do CI sem sessão), não há tela.
            return;
        };
        assert!(frame.width > 0 && frame.height > 0);
        assert_eq!(frame.bgra.len(), (frame.width * frame.height * 4) as usize);
        let jpeg = crate::screenshot::encode_jpeg(&frame).unwrap();
        assert!(jpeg.len() <= crate::screenshot::MAX_BYTES);
    }
}
