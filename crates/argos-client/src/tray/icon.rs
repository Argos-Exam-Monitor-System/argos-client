//! Desenho do ícone da bandeja em pixels: o olho do logo kit ARGOS
//! (`argos-icone-bandeja-claro.svg` e `-escuro.svg`), com a mesma geometria do SVG:
//! duas pálpebras em arco, com traço de ponta redonda, e a pupila. Colorido durante
//! a prova e cinza fora dela; a variante segue o tema da barra de tarefas.

/// Lado do ícone em pixels.
pub const ICON_SIZE: u32 = 32;

/// Tema da barra de tarefas do Windows, que decide a variante do ícone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TaskbarTheme {
    /// Barra clara: traço tinta (`argos-icone-bandeja-claro`).
    Light,
    /// Barra escura, o padrão do Windows 11: traço papiro (`argos-icone-bandeja-escuro`).
    #[default]
    Dark,
}

type Rgba = [u8; 4];

/// Cores do traço (pálpebras) e da pupila.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Palette {
    lid: Rgba,
    pupil: Rgba,
}

impl Palette {
    fn of(colored: bool, theme: TaskbarTheme) -> Self {
        match (colored, theme) {
            // Cores do logo kit: tinta + laranja-queimado; papiro + laranja do tema Sépia.
            (true, TaskbarTheme::Light) => Self {
                lid: [0x3A, 0x27, 0x16, 0xFF],
                pupil: [0xC2, 0x58, 0x1C, 0xFF],
            },
            (true, TaskbarTheme::Dark) => Self {
                lid: [0xF2, 0xE6, 0xC9, 0xFF],
                pupil: [0xE0, 0x7A, 0x2E, 0xFF],
            },
            // Fora da sessão: o mesmo olho em cinza, legível em cada barra.
            (false, TaskbarTheme::Light) => Self {
                lid: [0x5F, 0x5F, 0x5F, 0xFF],
                pupil: [0x9A, 0x9A, 0x9A, 0xFF],
            },
            (false, TaskbarTheme::Dark) => Self {
                lid: [0xC8, 0xC8, 0xC8, 0xFF],
                pupil: [0x8A, 0x8A, 0x8A, 0xFF],
            },
        }
    }
}

const CLEAR: Rgba = [0, 0, 0, 0];

// Geometria do `argos-icone-bandeja-*.svg` (viewBox -441 -441 882 882).
/// Metade do lado da área do desenho.
const VIEW_HALF: f64 = 441.0;
/// As duas pálpebras são arcos do mesmo círculo, espelhados no eixo horizontal.
const LID_RADIUS: f64 = 461.7;
/// Distância do centro do círculo da pálpebra ao centro do olho.
const LID_CENTER_OFFSET: f64 = 180.9;
/// Pontas das pálpebras: (±371,4; ±93,4).
const LID_END_X: f64 = 371.4;
const LID_END_Y: f64 = 93.4;
/// Metade do `stroke-width="106"`.
const LID_HALF_STROKE: f64 = 53.0;
const PUPIL_RADIUS: f64 = 129.6;

/// Distância de (x, y) à pálpebra de cima, com pontas redondas.
fn upper_lid_distance(x: f64, y: f64) -> f64 {
    let (dx, dy) = (x, y - LID_CENTER_OFFSET);
    let d = dx.hypot(dy);
    if d > 0.0 {
        // Ponto do círculo mais próximo: vale se estiver dentro do arco.
        let qx = dx / d * LID_RADIUS;
        let qy = dy / d * LID_RADIUS + LID_CENTER_OFFSET;
        if qx.abs() <= LID_END_X && qy <= -LID_END_Y {
            return (d - LID_RADIUS).abs();
        }
    }
    let to_left = (x + LID_END_X).hypot(y + LID_END_Y);
    let to_right = (x - LID_END_X).hypot(y + LID_END_Y);
    to_left.min(to_right)
}

/// Cor de um ponto do desenho, em coordenadas do viewBox (centro do olho em 0, 0).
fn eye_at(x: f64, y: f64, palette: Palette) -> Rgba {
    if x.hypot(y) <= PUPIL_RADIUS {
        return palette.pupil;
    }
    // A pálpebra de baixo é a de cima espelhada.
    let lid = upper_lid_distance(x, y).min(upper_lid_distance(x, -y));
    if lid <= LID_HALF_STROKE {
        palette.lid
    } else {
        CLEAR
    }
}

/// Pixels RGBA do ícone, com 4×4 amostras por pixel para suavizar as bordas.
pub fn icon_rgba(colored: bool, theme: TaskbarTheme) -> Vec<u8> {
    const SAMPLES: u32 = 4;
    let palette = Palette::of(colored, theme);
    let scale = 2.0 * VIEW_HALF / f64::from(ICON_SIZE);
    let mut out = Vec::with_capacity((ICON_SIZE * ICON_SIZE * 4) as usize);
    for py in 0..ICON_SIZE {
        for px in 0..ICON_SIZE {
            let mut sum = [0u32; 4];
            for sy in 0..SAMPLES {
                for sx in 0..SAMPLES {
                    let x = (f64::from(px) + (f64::from(sx) + 0.5) / f64::from(SAMPLES)) * scale
                        - VIEW_HALF;
                    let y = (f64::from(py) + (f64::from(sy) + 0.5) / f64::from(SAMPLES)) * scale
                        - VIEW_HALF;
                    let color = eye_at(x, y, palette);
                    // Soma com alfa pré-multiplicado, para a borda não puxar para o preto.
                    let alpha = u32::from(color[3]);
                    for (channel, value) in sum.iter_mut().zip(color).take(3) {
                        *channel += u32::from(value) * alpha;
                    }
                    sum[3] += alpha;
                }
            }
            let alpha_sum = sum[3];
            for channel in &sum[..3] {
                let value = channel.checked_div(alpha_sum).unwrap_or(0);
                out.push(u8::try_from(value).unwrap_or(u8::MAX));
            }
            out.push(u8::try_from(alpha_sum / (SAMPLES * SAMPLES)).unwrap_or(u8::MAX));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pixel(rgba: &[u8], x: u32, y: u32) -> &[u8] {
        let i = ((y * ICON_SIZE + x) * 4) as usize;
        &rgba[i..i + 4]
    }

    /// Pixel que cobre o ponto (x, y) do viewBox.
    fn at_view(rgba: &[u8], x: f64, y: f64) -> &[u8] {
        let to_px = |v: f64| ((v + VIEW_HALF) / (2.0 * VIEW_HALF) * f64::from(ICON_SIZE)) as u32;
        pixel(rgba, to_px(x), to_px(y))
    }

    #[test]
    fn lid_geometry_matches_the_svg_path() {
        // Pontos do `d` do SVG do kit ficam sobre o arco.
        for (x, y) in [
            (0.0, -280.8),
            (-245.5, -210.1),
            (371.4, -93.4),
            (-127.8, 262.8),
        ] {
            assert!(
                upper_lid_distance(x, y).min(upper_lid_distance(x, -y)) < 1.0,
                "({x}, {y}) fora do arco"
            );
        }
    }

    #[test]
    fn icon_has_the_right_size() {
        assert_eq!(
            icon_rgba(true, TaskbarTheme::Dark).len(),
            (ICON_SIZE * ICON_SIZE * 4) as usize
        );
    }

    #[test]
    fn colored_icon_uses_the_kit_colors() {
        let light = icon_rgba(true, TaskbarTheme::Light);
        let dark = icon_rgba(true, TaskbarTheme::Dark);

        // Pupila no centro, pálpebra no topo do arco, cantos transparentes.
        assert_eq!(at_view(&light, 0.0, 0.0), [0xC2, 0x58, 0x1C, 0xFF]);
        assert_eq!(at_view(&light, 0.0, -280.8), [0x3A, 0x27, 0x16, 0xFF]);
        assert_eq!(at_view(&dark, 0.0, 0.0), [0xE0, 0x7A, 0x2E, 0xFF]);
        assert_eq!(at_view(&dark, 0.0, -280.8), [0xF2, 0xE6, 0xC9, 0xFF]);
        assert_eq!(pixel(&light, 0, 0)[3], 0);
    }

    #[test]
    fn gap_between_lid_and_pupil_is_transparent() {
        assert_eq!(
            at_view(&icon_rgba(true, TaskbarTheme::Dark), 0.0, -190.0)[3],
            0
        );
    }

    #[test]
    fn outside_the_exam_the_icon_is_gray() {
        for theme in [TaskbarTheme::Light, TaskbarTheme::Dark] {
            let gray = icon_rgba(false, theme);
            for color in [at_view(&gray, 0.0, 0.0), at_view(&gray, 0.0, -280.8)] {
                assert!(
                    color[0] == color[1] && color[1] == color[2],
                    "{color:?} não é cinza"
                );
            }
        }
    }
}
