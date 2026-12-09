//! Print da tela inteira em JPEG (SPEC-013, 7.2). O GDI copia todos os monitores
//! já reduzidos à largura máxima; o WIC, o componente de imagens do próprio
//! Windows, gera o JPEG. Nada aqui grava a imagem em disco nem em log.

use std::ffi::c_void;
use std::mem::size_of;

use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CAPTUREBLT, CreateCompatibleBitmap, CreateCompatibleDC,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, GetDIBits, HALFTONE, HBITMAP, HDC, HGDIOBJ,
    ReleaseDC, SRCCOPY, SelectObject, SetBrushOrgEx, SetStretchBltMode, StretchBlt,
};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory2, GUID_ContainerFormatJpeg, GUID_WICPixelFormat24bppBGR,
    GUID_WICPixelFormat32bppBGR, IWICImagingFactory, WICBitmapDitherTypeNone,
    WICBitmapEncoderNoCache, WICBitmapPaletteTypeCustom,
};
use windows::Win32::System::Com::StructuredStorage::{
    CreateStreamOnHGlobal, IPropertyBag2, PROPBAG2,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
    STREAM_SEEK_END, STREAM_SEEK_SET,
};
use windows::Win32::System::Variant::{VARIANT, VT_R4};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};
use windows::core::{PWSTR, w};

use crate::{PRINT_LIMIT, PRINT_QUALITIES, PRINT_WIDTH, Screenshot};

/// Bytes por pixel da cópia da tela (azul, verde, vermelho e um byte sem uso).
const PIXEL: usize = 4;

/// Copia todos os monitores e gera o JPEG. `None` quando a tela não pôde ser
/// copiada ou o JPEG não coube no limite.
pub(crate) fn capture() -> Option<Screenshot> {
    let (pixels, width, height) = copy_screen()?;
    encode_print(&pixels, width, height)
}

/// JPEG a partir de pixels azul, verde, vermelho e um byte sem uso, linha a linha
/// de cima para baixo. Tenta as qualidades em ordem e fica com a primeira que cabe
/// no limite. Público para o ensaio gerar print sintético com o mesmo codificador.
pub fn encode_print(pixels: &[u8], width: u32, height: u32) -> Option<Screenshot> {
    let expected = usize::try_from(width)
        .ok()?
        .checked_mul(usize::try_from(height).ok()?)?
        .checked_mul(PIXEL)?;
    if width == 0 || height == 0 || width > PRINT_WIDTH || pixels.len() != expected {
        return None;
    }
    let _com = Com::start()?;
    PRINT_QUALITIES.iter().find_map(|quality| {
        let jpeg = encode(pixels, width, height, *quality)?;
        (jpeg.len() <= PRINT_LIMIT).then_some(Screenshot {
            jpeg,
            width,
            height,
        })
    })
}

/// Tamanho final: a largura da tela virtual até a largura máxima, com a altura na
/// mesma proporção. Nunca amplia.
fn fitted(width: i32, height: i32) -> Option<(i32, i32)> {
    if width <= 0 || height <= 0 {
        return None;
    }
    let limit = i32::try_from(PRINT_WIDTH).ok()?;
    if width <= limit {
        return Some((width, height));
    }
    let scaled = (i64::from(height) * i64::from(limit) + i64::from(width) / 2) / i64::from(width);
    Some((limit, i32::try_from(scaled.max(1)).ok()?))
}

/// Pixels da tela virtual inteira, já reduzidos, com largura e altura.
fn copy_screen() -> Option<(Vec<u8>, u32, u32)> {
    let _dpi = PerMonitorDpi::start();
    // SAFETY: consultas sem efeito colateral.
    let (left, top, width, height) = unsafe {
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        )
    };
    let (target_width, target_height) = fitted(width, height)?;
    let screen = ScreenDc::open()?;
    let memory = MemoryDc::open(screen.0)?;
    let bitmap = Bitmap::create(screen.0, target_width, target_height)?;
    // SAFETY: os três objetos acima são válidos até o fim da função; o bitmap volta
    // a ser desligado do contexto antes de ser apagado (`Selected`).
    unsafe {
        let _selected = Selected::new(memory.0, HGDIOBJ(bitmap.0.0))?;
        // Redução por média de área, que preserva o texto miúdo melhor que o descarte
        // de pixels. O ponto de origem do pincel é exigido pelo modo HALFTONE.
        SetStretchBltMode(memory.0, HALFTONE);
        let _ = SetBrushOrgEx(memory.0, 0, 0, None);
        StretchBlt(
            memory.0,
            0,
            0,
            target_width,
            target_height,
            Some(screen.0),
            left,
            top,
            width,
            height,
            SRCCOPY | CAPTUREBLT,
        )
        .ok()
        .ok()?;
    }
    let width = u32::try_from(target_width).ok()?;
    let height = u32::try_from(target_height).ok()?;
    let mut pixels =
        vec![0u8; usize::try_from(width).ok()? * usize::try_from(height).ok()? * PIXEL];
    let mut info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: u32::try_from(size_of::<BITMAPINFOHEADER>()).ok()?,
            biWidth: target_width,
            // Altura negativa: linhas de cima para baixo, como o WIC espera.
            biHeight: -target_height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    // SAFETY: o buffer tem exatamente largura × altura × 4 bytes, o formato pedido em
    // `info`; o bitmap não está selecionado em nenhum contexto nesta chamada.
    let lines = unsafe {
        GetDIBits(
            memory.0,
            bitmap.0,
            0,
            height,
            Some(pixels.as_mut_ptr().cast::<c_void>()),
            &mut info,
            DIB_RGB_COLORS,
        )
    };
    (u32::try_from(lines).ok()? == height).then_some((pixels, width, height))
}

/// Um JPEG na qualidade dada (0 a 1).
fn encode(pixels: &[u8], width: u32, height: u32, quality: f32) -> Option<Vec<u8>> {
    // SAFETY: COM iniciado nesta thread por quem chama; os objetos criados aqui só
    // são usados nesta função e são liberados ao sair dela.
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory2, None, CLSCTX_INPROC_SERVER).ok()?;
        let source = factory
            .CreateBitmapFromMemory(
                width,
                height,
                &GUID_WICPixelFormat32bppBGR,
                width.checked_mul(4)?,
                pixels,
            )
            .ok()?;
        // O JPEG do WIC grava em 24 bits; a conversão descarta o byte sem uso.
        let converter = factory.CreateFormatConverter().ok()?;
        converter
            .Initialize(
                &source,
                &GUID_WICPixelFormat24bppBGR,
                WICBitmapDitherTypeNone,
                None,
                0.0,
                WICBitmapPaletteTypeCustom,
            )
            .ok()?;
        let stream = CreateStreamOnHGlobal(Default::default(), true).ok()?;
        let encoder = factory
            .CreateEncoder(&GUID_ContainerFormatJpeg, std::ptr::null())
            .ok()?;
        encoder.Initialize(&stream, WICBitmapEncoderNoCache).ok()?;
        let mut frame = None;
        let mut options: Option<IPropertyBag2> = None;
        encoder.CreateNewFrame(&mut frame, &mut options).ok()?;
        let (frame, options) = (frame?, options?);
        let name = w!("ImageQuality");
        let option = PROPBAG2 {
            pstrName: PWSTR(name.as_ptr().cast_mut()),
            ..Default::default()
        };
        let mut value = VARIANT::default();
        {
            let inner = &mut *value.Anonymous.Anonymous;
            inner.vt = VT_R4;
            inner.Anonymous.fltVal = quality;
        }
        options.Write(1, &option, &value).ok()?;
        frame.Initialize(&options).ok()?;
        frame.SetSize(width, height).ok()?;
        let mut format = GUID_WICPixelFormat24bppBGR;
        frame.SetPixelFormat(&mut format).ok()?;
        if format != GUID_WICPixelFormat24bppBGR {
            return None;
        }
        frame.WriteSource(&converter, std::ptr::null()).ok()?;
        frame.Commit().ok()?;
        encoder.Commit().ok()?;
        let mut size = 0u64;
        stream.Seek(0, STREAM_SEEK_END, Some(&mut size)).ok()?;
        stream.Seek(0, STREAM_SEEK_SET, None).ok()?;
        let length = u32::try_from(size).ok()?;
        let mut jpeg = vec![0u8; usize::try_from(length).ok()?];
        let mut read = 0u32;
        stream
            .Read(jpeg.as_mut_ptr().cast::<c_void>(), length, Some(&mut read))
            .ok()
            .ok()?;
        (read == length).then_some(jpeg)
    }
}

/// COM iniciado nesta thread enquanto o valor existir. A thread que já usa COM em
/// outro modo continua com ele: o WIC funciona nos dois.
struct Com(bool);

impl Com {
    fn start() -> Option<Self> {
        // SAFETY: par com o `CoUninitialize` do `Drop`, na mesma thread.
        let result = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if result.is_ok() {
            Some(Self(true))
        } else if result == windows::Win32::Foundation::RPC_E_CHANGED_MODE {
            Some(Self(false))
        } else {
            None
        }
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: par do `CoInitializeEx` que deu certo, na mesma thread.
            unsafe { CoUninitialize() };
        }
    }
}

/// A thread lê a tela em pixels reais, sem a escala de cada monitor, enquanto o
/// valor existir; depois volta ao modo anterior.
struct PerMonitorDpi(windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT);

impl PerMonitorDpi {
    fn start() -> Self {
        // SAFETY: muda só a thread atual; o modo anterior volta no `Drop`.
        Self(unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) })
    }
}

impl Drop for PerMonitorDpi {
    fn drop(&mut self) {
        if !self.0.0.is_null() {
            // SAFETY: devolve o modo que a thread tinha antes.
            unsafe { SetThreadDpiAwarenessContext(self.0) };
        }
    }
}

/// Contexto de desenho da tela inteira.
struct ScreenDc(HDC);

impl ScreenDc {
    fn open() -> Option<Self> {
        // SAFETY: devolvido no `Drop`.
        let dc = unsafe { GetDC(None) };
        (!dc.is_invalid()).then_some(Self(dc))
    }
}

impl Drop for ScreenDc {
    fn drop(&mut self) {
        // SAFETY: obtido por `GetDC(None)`.
        unsafe { ReleaseDC(None, self.0) };
    }
}

/// Contexto de desenho em memória, compatível com a tela.
struct MemoryDc(HDC);

impl MemoryDc {
    fn open(screen: HDC) -> Option<Self> {
        // SAFETY: apagado no `Drop`.
        let dc = unsafe { CreateCompatibleDC(Some(screen)) };
        (!dc.is_invalid()).then_some(Self(dc))
    }
}

impl Drop for MemoryDc {
    fn drop(&mut self) {
        // SAFETY: criado por `CreateCompatibleDC`.
        let _ = unsafe { DeleteDC(self.0) };
    }
}

struct Bitmap(HBITMAP);

impl Bitmap {
    fn create(screen: HDC, width: i32, height: i32) -> Option<Self> {
        // SAFETY: apagado no `Drop`.
        let bitmap = unsafe { CreateCompatibleBitmap(screen, width, height) };
        (!bitmap.is_invalid()).then_some(Self(bitmap))
    }
}

impl Drop for Bitmap {
    fn drop(&mut self) {
        // SAFETY: criado por `CreateCompatibleBitmap` e já fora de qualquer contexto.
        let _ = unsafe { DeleteObject(HGDIOBJ(self.0.0)) };
    }
}

/// Objeto selecionado num contexto; o anterior volta no `Drop`.
struct Selected {
    dc: HDC,
    previous: HGDIOBJ,
}

impl Selected {
    /// # Safety
    /// `dc` e `object` precisam valer enquanto o valor existir.
    unsafe fn new(dc: HDC, object: HGDIOBJ) -> Option<Self> {
        // SAFETY: garantido por quem chama.
        let previous = unsafe { SelectObject(dc, object) };
        (!previous.is_invalid()).then_some(Self { dc, previous })
    }
}

impl Drop for Selected {
    fn drop(&mut self) {
        // SAFETY: devolve o objeto que o contexto tinha antes.
        unsafe { SelectObject(self.dc, self.previous) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Imagem sintética: faixas de cor e um degradê, sem ler a tela.
    fn synthetic(width: u32, height: u32) -> Vec<u8> {
        let mut pixels = Vec::with_capacity((width * height) as usize * PIXEL);
        for y in 0..height {
            for x in 0..width {
                pixels.extend_from_slice(&[
                    (x % 256) as u8,
                    (y % 256) as u8,
                    ((x / 64 + y / 64) % 2 * 200) as u8,
                    0,
                ]);
            }
        }
        pixels
    }

    #[test]
    fn the_print_keeps_the_proportion_and_never_grows() {
        assert_eq!(fitted(1920, 1080), Some((1920, 1080)));
        assert_eq!(fitted(1366, 768), Some((1366, 768)));
        assert_eq!(fitted(3840, 1080), Some((1920, 540)));
        assert_eq!(fitted(3840, 2160), Some((1920, 1080)));
        assert_eq!(fitted(5760, 1080), Some((1920, 360)));
        assert_eq!(fitted(0, 1080), None);
        assert_eq!(fitted(1920, -1), None);
    }

    #[test]
    fn a_synthetic_image_becomes_a_jpeg_within_the_limits() {
        let print = encode_print(&synthetic(1920, 1080), 1920, 1080).expect("JPEG");
        assert_eq!((print.width, print.height), (1920, 1080));
        assert!(print.jpeg.len() <= PRINT_LIMIT);
        assert_eq!(&print.jpeg[..3], &[0xFF, 0xD8, 0xFF]);
        assert_eq!(&print.jpeg[print.jpeg.len() - 2..], &[0xFF, 0xD9]);
    }

    #[test]
    fn a_lower_quality_gives_a_smaller_jpeg() {
        let pixels = synthetic(640, 480);
        let _com = Com::start().expect("COM");
        let high = encode(&pixels, 640, 480, 0.8).expect("JPEG");
        let low = encode(&pixels, 640, 480, 0.4).expect("JPEG");
        assert!(low.len() < high.len());
    }

    #[test]
    fn pixels_that_do_not_match_the_size_are_refused() {
        assert!(encode_print(&[0; 16], 2, 3).is_none());
        assert!(encode_print(&[], 0, 0).is_none());
        let wide = PRINT_WIDTH + 1;
        assert!(encode_print(&vec![0; wide as usize * PIXEL], wide, 1).is_none());
    }
}
