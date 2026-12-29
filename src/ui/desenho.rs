//! Desenhos em cairo: mostrador do analógico e mapa do touchpad.
use crate::controle::medidas::{Analogico, COLUNAS, LINHAS, SETORES};
use crate::controle::relatorio::{TOUCH_ALTURA, TOUCH_LARGURA};
use adw::gtk::{cairo, gdk};
use adw::prelude::*;
use adw::{glib, gtk};
use std::cell::RefCell;
use std::f64::consts::TAU;
use std::rc::Rc;

fn pintar(cr: &cairo::Context, cor: &gdk::RGBA, alfa: f64) {
    cr.set_source_rgba(f64::from(cor.red()), f64::from(cor.green()), f64::from(cor.blue()), alfa);
}

fn destaque() -> gdk::RGBA {
    adw::StyleManager::default().accent_color_rgba()
}

/// Área que redesenha um valor guardado.
pub(super) struct Quadro<T> {
    pub(super) area: gtk::DrawingArea,
    valor: Rc<RefCell<T>>,
}

impl<T: Default + 'static> Quadro<T> {
    fn novo(
        largura: i32,
        altura: i32,
        rotulo: &str,
        desenhar: fn(&T, &gdk::RGBA, &cairo::Context, f64, f64) -> Result<(), cairo::Error>,
    ) -> Self {
        let area = gtk::DrawingArea::builder().content_width(largura).content_height(altura).halign(gtk::Align::Center).build();
        area.update_property(&[gtk::accessible::Property::Label(rotulo)]);
        let valor: Rc<RefCell<T>> = Rc::default();
        let dele = Rc::clone(&valor);
        area.set_draw_func(move |a, cr, l, h| {
            if let Err(e) = desenhar(&dele.borrow(), &a.color(), cr, f64::from(l), f64::from(h)) {
                glib::g_warning!("dualsense-oficina", "desenho falhou: {e}");
            }
        });
        Self { area, valor }
    }

    pub(super) fn mostrar(&self, valor: T) {
        *self.valor.borrow_mut() = valor;
        self.area.queue_draw();
    }
}

pub(super) fn analogico(rotulo: &str) -> Quadro<Analogico> {
    Quadro::novo(210, 210, rotulo, |a, frente, cr, l, h| {
        // Sobra espaço para o alcance que passa de 100%.
        let (cx, cy, r) = (l / 2.0, h / 2.0, l.min(h) / 2.0 * 0.78);
        cr.set_line_width(1.0);
        pintar(cr, frente, 0.08);
        cr.arc(cx, cy, r, 0.0, TAU);
        cr.fill()?;
        pintar(cr, frente, 0.3);
        cr.arc(cx, cy, r, 0.0, TAU);
        cr.stroke()?;
        for (dx, dy) in [(r, 0.0), (0.0, r)] {
            cr.move_to(cx - dx, cy - dy);
            cr.line_to(cx + dx, cy + dy);
        }
        cr.stroke()?;

        let cor = destaque();
        pintar(cr, &cor, 0.35);
        #[expect(clippy::cast_precision_loss, reason = "48 setores")]
        for (i, alcance) in a.alcance.iter().enumerate().filter(|(_, v)| **v > 0.0) {
            let inicio = i as f64 / SETORES as f64 * TAU;
            cr.move_to(cx, cy);
            cr.arc(cx, cy, r * f64::from(*alcance), inicio, inicio + TAU / SETORES as f64);
            cr.close_path();
        }
        cr.fill()?;
        let [x, y] = a.posicao.map(f64::from);
        pintar(cr, &cor, 1.0);
        cr.arc(cx + x * r, cy + y * r, 6.0, 0.0, TAU);
        cr.fill()
    })
}

#[derive(Default)]
pub(super) struct Toques {
    pub(super) mapa: [[bool; COLUNAS]; LINHAS],
    pub(super) dedos: [Option<(u16, u16)>; 2],
}

#[expect(clippy::cast_precision_loss, reason = "índices de 12 por 6")]
pub(super) fn touchpad() -> Quadro<Toques> {
    Quadro::novo(420, 236, "Mapa do touchpad", |t, frente, cr, l, h| {
        let (cl, ch) = (l / COLUNAS as f64, h / LINHAS as f64);
        let cor = destaque();
        for (y, linha) in t.mapa.iter().enumerate() {
            for (x, tocada) in linha.iter().enumerate() {
                if *tocada {
                    pintar(cr, &cor, 0.35);
                } else {
                    pintar(cr, frente, 0.08);
                }
                cr.rectangle(x as f64 * cl + 1.0, y as f64 * ch + 1.0, cl - 2.0, ch - 2.0);
                cr.fill()?;
            }
        }
        pintar(cr, &cor, 1.0);
        for (x, y) in t.dedos.iter().flatten() {
            cr.arc(f64::from(*x) / f64::from(TOUCH_LARGURA) * l, f64::from(*y) / f64::from(TOUCH_ALTURA) * h, 10.0, 0.0, TAU);
            cr.fill()?;
        }
        Ok(())
    })
}
