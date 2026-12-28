//! Draws any Rune view to a PNG without a window, for previews, tests and README pictures.

use rune::{Cx, El};

pub fn render_png<S: 'static>(
    state: S,
    view: fn(&S, &mut Cx<S>) -> El,
    size: (f32, f32),
    scale: f32,
    out_path: &str,
) -> anyhow::Result<()> {
    use rune::render::cpu_boot::{CpuPainter, Scene, Target};
    let (w_pt, h_pt) = size;
    let mut rt = rune::Runtime::new(state, view, (w_pt, h_pt), rune::Env::new(true, scale));
    for font_bytes in rune_theme_opencode::FONTS {
        rt.add_font(font_bytes.to_vec());
    }
    rt.set_font_families(rune_theme_opencode::FAMILIES.0, rune_theme_opencode::FAMILIES.1);
    rt.frame(0.0);
    rt.frame(0.1);
    rt.frame(0.5);
    let px_w = (w_pt * scale).round() as u32;
    let px_h = (h_pt * scale).round() as u32;
    let stride = px_w as usize * 4;
    let mut bgra = vec![0u8; stride * px_h as usize];
    let mut painter = CpuPainter::new(2);
    {
        let core = rt.core_mut();
        painter.fill_masks(&mut core.text.atlas);
        let scene = Scene::new(&core.instances, &core.text.atlas, &core.images, (px_w, px_h), core.clear_color())
            .srgb_blend(core.srgb_blend());
        painter
            .paint(&scene, &mut Target::with_stride(&mut bgra, px_w, px_h, stride))
            .map_err(|e| anyhow::anyhow!("CpuPainter failed: {e:?}"))?;
    }
    let mut rgba = vec![0u8; bgra.len()];
    for (src, dst) in bgra.chunks_exact(4).zip(rgba.chunks_exact_mut(4)) {
        let a = src[3];
        if a == 255 {
            dst.copy_from_slice(&[src[2], src[1], src[0], 255]);
        } else if a > 0 {
            let af = a as f32 / 255.0;
            dst[0] = (src[2] as f32 / af).round().clamp(0.0, 255.0) as u8;
            dst[1] = (src[1] as f32 / af).round().clamp(0.0, 255.0) as u8;
            dst[2] = (src[0] as f32 / af).round().clamp(0.0, 255.0) as u8;
            dst[3] = a;
        }
    }
    let fp = rune::FramePixels { width: px_w, height: px_h, scale, rgba: rgba.into() };
    let png = fp.to_png().ok_or_else(|| anyhow::anyhow!("PNG encode failed"))?;
    std::fs::write(out_path, png)?;
    Ok(())
}
