//! VISIBLE-COUNT (EC-U6, decisão do usuário 16/12): quais janelas estão de fato na tela.
//!
//! "Visível" = não minimizada, no espaço de trabalho/monitor que está na tela e NÃO totalmente
//! coberta pelas janelas acima dela. Função pura, comum a todas as plataformas: cada backend só
//! preenche [`WindowVisibility`] no [`WindowRecord`]. Registro sem `visibility` (backend que não
//! sabe) → não visível: só a janela em foco conta, como antes.

use super::{WindowGeometry, WindowRecord};

/// O que o backend sabe sobre a janela estar na tela.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct WindowVisibility {
    /// Minimizada, escondida ou "cloaked" (W: UWP suspenso / outra área de trabalho virtual).
    pub minimized: bool,
    /// Está num espaço de trabalho que aparece em algum monitor agora.
    pub on_screen_workspace: bool,
    /// Espaço de trabalho (Hyprland). `None` = um espaço só (W) → todas competem entre si.
    pub workspace: Option<i64>,
    /// Ordem de empilhamento: 0 = topo. `None` = desconhecida (não calcula cobertura por retângulo).
    pub z: Option<u32>,
}

/// Para cada registro, `true` se a janela está visível (ver módulo).
pub fn visible_window_flags(records: &[WindowRecord]) -> Vec<bool> {
    // Candidatas: o backend sabe, não minimizada, num workspace na tela.
    let on_screen = |r: &WindowRecord| {
        r.visibility
            .is_some_and(|v| !v.minimized && v.on_screen_workspace)
    };
    records
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let Some(v) = r.visibility else {
                return false;
            };
            if !on_screen(r) {
                return false;
            }
            if r.geometry.is_some_and(|g| g.w <= 0 || g.h <= 0) {
                return false;
            }
            let same_ws = |o: &WindowRecord| match (v.workspace, o.visibility.and_then(|ov| ov.workspace)) {
                (Some(a), Some(b)) => a == b,
                (None, None) => true,
                _ => false,
            };
            // Fullscreen de OUTRA janela no mesmo workspace (Hyprland) cobre tudo dele.
            if v.workspace.is_some()
                && !r.fullscreen
                && records
                    .iter()
                    .enumerate()
                    .any(|(j, o)| j != i && o.fullscreen && on_screen(o) && same_ws(o))
            {
                return false;
            }
            // Cobertura por retângulos: só com ordem z e geometria conhecidas.
            let (Some(z), Some(g)) = (v.z, r.geometry) else {
                return true;
            };
            let covers: Vec<WindowGeometry> = records
                .iter()
                .enumerate()
                .filter(|(j, o)| {
                    *j != i
                        && on_screen(o)
                        && same_ws(o)
                        && o.visibility.and_then(|ov| ov.z).is_some_and(|oz| oz < z)
                })
                .filter_map(|(_, o)| o.geometry)
                .collect();
            !rect_fully_covered(g, &covers)
        })
        .collect()
}

/// `true` se `target` está inteiramente dentro da união de `covers` (compressão de coordenadas).
fn rect_fully_covered(target: WindowGeometry, covers: &[WindowGeometry]) -> bool {
    let (tx0, ty0, tx1, ty1) = (target.x, target.y, target.x + target.w, target.y + target.h);
    if tx1 <= tx0 || ty1 <= ty0 {
        return true;
    }
    let clipped: Vec<(i64, i64, i64, i64)> = covers
        .iter()
        .filter_map(|c| {
            let (x0, y0) = (c.x.max(tx0), c.y.max(ty0));
            let (x1, y1) = ((c.x + c.w).min(tx1), (c.y + c.h).min(ty1));
            (x1 > x0 && y1 > y0).then_some((x0, y0, x1, y1))
        })
        .collect();
    if clipped.is_empty() {
        return false;
    }
    let mut xs = vec![tx0, tx1];
    let mut ys = vec![ty0, ty1];
    for &(x0, y0, x1, y1) in &clipped {
        xs.extend([x0, x1]);
        ys.extend([y0, y1]);
    }
    xs.sort_unstable();
    xs.dedup();
    ys.sort_unstable();
    ys.dedup();
    for xw in xs.windows(2) {
        for yw in ys.windows(2) {
            // Célula [xw0,xw1)×[yw0,yw1): coberta se algum retângulo a contém inteira.
            let covered = clipped
                .iter()
                .any(|&(x0, y0, x1, y1)| x0 <= xw[0] && xw[1] <= x1 && y0 <= yw[0] && yw[1] <= y1);
            if !covered {
                return false;
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn win(addr: &str, x: i64, y: i64, w: i64, h: i64, z: u32) -> WindowRecord {
        WindowRecord {
            address: addr.to_string(),
            class: addr.to_string(),
            title: addr.to_string(),
            geometry: Some(WindowGeometry { x, y, w, h }),
            visibility: Some(WindowVisibility {
                minimized: false,
                on_screen_workspace: true,
                workspace: None,
                z: Some(z),
            }),
            ..Default::default()
        }
    }

    fn on_ws(mut r: WindowRecord, ws: i64, on_screen: bool) -> WindowRecord {
        let v = r.visibility.as_mut().unwrap();
        v.workspace = Some(ws);
        v.on_screen_workspace = on_screen;
        r
    }

    // Gabarito 1: lado a lado → as duas visíveis.
    #[test]
    fn vc_side_by_side_both_visible() {
        let l = vec![win("a", 0, 0, 960, 1080, 0), win("b", 960, 0, 960, 1080, 1)];
        assert_eq!(visible_window_flags(&l), vec![true, true]);
    }

    // Gabarito 2: B 100% coberta por A (acima).
    #[test]
    fn vc_fully_covered_by_one_window_is_hidden() {
        let l = vec![win("a", 0, 0, 1920, 1080, 0), win("b", 100, 100, 800, 600, 1)];
        assert_eq!(visible_window_flags(&l), vec![true, false]);
    }

    // Cobertura exata (mesmo retângulo) também esconde.
    #[test]
    fn vc_same_rect_below_is_hidden() {
        let l = vec![win("a", 0, 0, 800, 600, 0), win("b", 0, 0, 800, 600, 1)];
        assert_eq!(visible_window_flags(&l), vec![true, false]);
    }

    // Gabarito 3: 1 px aparecendo → conta.
    #[test]
    fn vc_one_pixel_uncovered_is_visible() {
        let l = vec![win("a", 0, 0, 1919, 1080, 0), win("b", 0, 0, 1920, 1080, 1)];
        assert_eq!(visible_window_flags(&l), vec![true, true]);
    }

    // Gabarito 4: coberta pela UNIÃO de 2 janelas (nenhuma sozinha cobre).
    #[test]
    fn vc_covered_by_union_of_two_is_hidden() {
        let l = vec![
            win("a", 0, 0, 960, 1080, 0),
            win("c", 960, 0, 960, 1080, 1),
            win("b", 100, 100, 1500, 800, 2),
        ];
        assert_eq!(visible_window_flags(&l), vec![true, true, false]);
    }

    // A janela de cima só cobre se estiver ACIMA (z menor); a de baixo não esconde a de cima.
    #[test]
    fn vc_window_below_never_covers_window_above() {
        let l = vec![win("b", 100, 100, 800, 600, 0), win("a", 0, 0, 1920, 1080, 1)];
        assert_eq!(visible_window_flags(&l), vec![true, true]);
    }

    // Janela minimizada por cima não cobre ninguém; a minimizada não conta (gabarito 5).
    #[test]
    fn vc_minimized_not_visible_and_does_not_cover() {
        let mut a = win("a", 0, 0, 1920, 1080, 0);
        a.visibility.as_mut().unwrap().minimized = true;
        let l = vec![a, win("b", 100, 100, 800, 600, 1)];
        assert_eq!(visible_window_flags(&l), vec![false, true]);
    }

    // Gabarito 6: outro workspace (fora da tela) → não conta e não cobre.
    #[test]
    fn vc_other_workspace_not_visible_and_does_not_cover() {
        let a = on_ws(win("a", 0, 0, 1920, 1080, 0), 2, false);
        let b = on_ws(win("b", 100, 100, 800, 600, 1), 1, true);
        assert_eq!(visible_window_flags(&[a, b]), vec![false, true]);
    }

    // Gabarito 7: 2 monitores, workspace ativo em cada → as duas contam.
    #[test]
    fn vc_two_monitors_each_active_workspace_visible() {
        let a = on_ws(win("a", 0, 0, 1920, 1080, 0), 1, true);
        let b = on_ws(win("b", 1920, 0, 1920, 1080, 1), 5, true);
        assert_eq!(visible_window_flags(&[a, b]), vec![true, true]);
    }

    // Gabarito 11: fullscreen de outra janela no mesmo workspace → as de baixo não contam.
    #[test]
    fn vc_fullscreen_same_workspace_hides_others() {
        let mut f = on_ws(win("f", 0, 0, 10, 10, 5), 1, true); // geometria/ordem não importam
        f.fullscreen = true;
        let b = on_ws(win("b", 960, 0, 960, 1080, 0), 1, true);
        let c = on_ws(win("c", 1920, 0, 1920, 1080, 1), 2, true); // outro monitor/workspace
        assert_eq!(visible_window_flags(&[f, b, c]), vec![true, false, true]);
    }

    // Fullscreen numa área de trabalho sem workspace (W) não esconde por regra: só por retângulo.
    #[test]
    fn vc_fullscreen_without_workspace_uses_rect_only() {
        let mut f = win("f", 0, 0, 1920, 1080, 0);
        f.fullscreen = true;
        let b = win("b", 1920, 0, 800, 600, 1); // 2º monitor
        assert_eq!(visible_window_flags(&[f, b]), vec![true, true]);
    }

    // Gabarito 10: backend sem suporte (sem `visibility`) / lista vazia → ninguém visível.
    #[test]
    fn vc_unknown_backend_and_empty_list() {
        assert!(visible_window_flags(&[]).is_empty());
        let r = WindowRecord { title: "x".into(), ..Default::default() };
        assert_eq!(visible_window_flags(&[r]), vec![false]);
    }

    // Sem ordem z/geometria (L sem empilhamento confiável): visível se no workspace da tela.
    #[test]
    fn vc_no_z_or_geometry_counts_if_on_screen_workspace() {
        let mut a = win("a", 0, 0, 1920, 1080, 0);
        let mut b = win("b", 100, 100, 800, 600, 1);
        b.visibility.as_mut().unwrap().z = None;
        a.geometry = None;
        assert_eq!(visible_window_flags(&[a, b]), vec![true, true]);
    }

    // Janela de tamanho zero não está na tela.
    #[test]
    fn vc_zero_size_window_not_visible() {
        let l = vec![win("a", 0, 0, 0, 600, 0)];
        assert_eq!(visible_window_flags(&l), vec![false]);
    }

    // Janela coberta só em parte por uma de outro workspace NÃO é coberta (mesmos retângulos).
    #[test]
    fn vc_cover_only_counts_same_workspace() {
        let a = on_ws(win("a", 0, 0, 1920, 1080, 0), 2, true);
        let b = on_ws(win("b", 100, 100, 800, 600, 1), 1, true);
        assert_eq!(visible_window_flags(&[a, b]), vec![true, true]);
    }

    #[test]
    fn vc_rect_union_cover_helper() {
        let t = WindowGeometry { x: 0, y: 0, w: 10, h: 10 };
        let half_l = WindowGeometry { x: -5, y: -5, w: 10, h: 20 };
        let half_r = WindowGeometry { x: 5, y: 0, w: 5, h: 10 };
        assert!(rect_fully_covered(t, &[half_l, half_r]));
        let gap = WindowGeometry { x: 6, y: 0, w: 4, h: 10 };
        assert!(!rect_fully_covered(t, &[half_l, gap]));
        assert!(!rect_fully_covered(t, &[]));
    }
}
