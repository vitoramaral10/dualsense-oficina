//! Página do que se sente e ouve: vibração, resistência dos gatilhos, luz, alto-falante, fone e microfone.
use super::linha;
use crate::audio::{self, Lado, Microfone};
use crate::controle::Modelo;
use crate::controle::relatorio::Gatilho;
use crate::controle::trabalhador::{Aviso, Foto, Pedido, Trabalhador};
use adw::prelude::*;
use adw::{glib, gtk};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::Sender;
use std::time::Duration;

pub(super) struct Pagina {
    pub(super) raiz: gtk::ScrolledWindow,
    /// 8BitDo e Xbox só vibram.
    luz: adw::PreferencesGroup,
    som: adw::PreferencesGroup,
    saida: adw::ActionRow,
    microfone: adw::ActionRow,
    nivel: gtk::LevelBar,
    rms: Arc<AtomicU32>,
    /// Um teste de som por vez.
    ocupado: Arc<AtomicBool>,
    /// Esquerdo e direito só fazem sentido no fone: o alto-falante é um só.
    lados_do_fone: [gtk::Button; 2],
    outros_de_som: [gtk::Button; 2],
}

fn botao(rotulo: &str, t: &Rc<Trabalhador>, pedidos: &[Pedido]) -> gtk::Button {
    let b = gtk::Button::with_label(rotulo);
    let (t, pedidos) = (Rc::clone(t), pedidos.to_vec());
    b.connect_clicked(move |_| pedidos.iter().for_each(|p| t.pedir(p.clone())));
    b
}

impl Pagina {
    pub(super) fn nova(t: &Rc<Trabalhador>, avisos: &Sender<Aviso>, estreita: &adw::Breakpoint) -> Self {
        let vibracao =
            adw::PreferencesGroup::builder().title("Vibração").description("Segure o controle. Cada teste dura 1,5 segundo.").build();
        for (titulo, texto, esquerda, direita) in [
            ("Motor esquerdo", "Mais grave e forte", true, false),
            ("Motor direito", "Mais fino", false, true),
            ("Os dois", "", true, true),
        ] {
            vibracao.add(&linha(titulo, texto, &[&botao("Vibrar", t, &[Pedido::Vibrar { esquerda, direita }])]));
        }

        let gatilhos = adw::PreferencesGroup::builder()
            .title("Resistência dos gatilhos")
            .description("Aperte duro e solto. Os dois lados devem ter o mesmo peso, sem estalo.")
            .build();
        for (nome, g) in [("L2", Gatilho::L2), ("R2", Gatilho::R2)] {
            let (duro, solto) = (botao("Duro", t, &[Pedido::Resistencia(g, true)]), botao("Solto", t, &[Pedido::Resistencia(g, false)]));
            gatilhos.add(&linha(nome, "", &[&duro, &solto]));
        }

        let luz = adw::PreferencesGroup::builder().title("Luz").build();
        let cores = [("Vermelho", (255, 0, 0)), ("Verde", (0, 255, 0)), ("Azul", (0, 0, 255))]
            .map(|(n, (r, g, b))| botao(n, t, &[Pedido::Luz(r, g, b)]));
        luz.add(&linha("Barra em volta do touchpad", "", &cores.each_ref()));

        let ocupado = Arc::new(AtomicBool::new(false));
        let rms = Arc::new(AtomicU32::new(0));
        let som = adw::PreferencesGroup::builder().title("Som").build();
        let lados = [("Esquerdo", Lado::Esquerdo), ("Direito", Lado::Direito), ("Os dois", Lado::Ambos)].map(|(nome, lado)| {
            let b = gtk::Button::with_label(nome);
            ao_clicar(&b, t, &ocupado, avisos, move || audio::tocar_tom(lado).map(|()| None));
            b
        });
        let saida = linha("Saída", "", &lados.each_ref());
        som.add(&saida);
        let gravar = gtk::Button::with_label("Gravar 5 s e ouvir");
        let nivel_dele = Arc::clone(&rms);
        ao_clicar(&gravar, t, &ocupado, avisos, move || {
            Ok(Some(match audio::testar_microfone(&nivel_dele)? {
                Microfone::Captou => "Microfone captou som. Confira na gravação se a voz saiu clara.",
                Microfone::SoChiado => "O nível quase não variou. Se você falou, o microfone não está captando.",
                Microfone::Mudo => "Silêncio total: o microfone está no mudo. Aperte o botão de mudo e repita.",
            }))
        });
        let nivel = gtk::LevelBar::builder().valign(gtk::Align::Center).width_request(120).build();
        let microfone = linha("Microfone", "", &[&gravar]);
        microfone.add_suffix(&nivel);
        som.add(&microfone);

        let [esquerdo, direito, ambos] = lados;
        let raiz = super::colunas(estreita, &[vibracao.upcast_ref(), luz.upcast_ref()], &[gatilhos.upcast_ref(), som.upcast_ref()]);
        Self { raiz, luz, som, saida, microfone, nivel, rms, ocupado, lados_do_fone: [esquerdo, direito], outros_de_som: [ambos, gravar] }
    }

    pub(super) fn atualizar(&self, foto: &Foto) {
        if !self.raiz.is_mapped() {
            return;
        }
        let completo = foto.modelo == Modelo::DualSense;
        self.luz.set_visible(completo);
        super::mostrar_coluna(&self.som, completo);
        if !completo {
            return;
        }
        let e = &foto.entrada;
        self.saida.set_subtitle(if e.fone {
            "Vai tocar no fone conectado"
        } else {
            "Vai tocar no alto-falante. Conecte um fone para testar cada lado."
        });
        let qual = if e.mic_externo { "Do headset" } else { "Interno" };
        self.microfone
            .set_subtitle(&format!("{qual}{}. Fale perto do controle durante a gravação.", if e.mudo { ", no mudo" } else { "" }));
        self.nivel.set_value((f64::from(self.rms.load(Ordering::Relaxed)) / 2000.0).min(1.0));
        let livre = !self.ocupado.load(Ordering::Relaxed);
        self.outros_de_som.iter().for_each(|b| b.set_sensitive(livre));
        self.lados_do_fone.iter().for_each(|b| b.set_sensitive(livre && e.fone));
    }
}

/// Roda o teste de som em outra thread, depois de o controle abrir a rota de áudio.
fn ao_clicar(
    botao: &gtk::Button,
    t: &Rc<Trabalhador>,
    ocupado: &Arc<AtomicBool>,
    avisos: &Sender<Aviso>,
    teste: impl Fn() -> anyhow::Result<Option<&'static str>> + Clone + Send + 'static,
) {
    let (t, ocupado, avisos) = (Rc::clone(t), Arc::clone(ocupado), avisos.clone());
    botao.connect_clicked(move |_| {
        if ocupado.swap(true, Ordering::Relaxed) {
            return;
        }
        t.pedir(Pedido::PrepararAudio);
        let (ocupado, avisos, teste) = (Arc::clone(&ocupado), avisos.clone(), teste.clone());
        glib::timeout_add_local_once(Duration::from_millis(300), move || {
            std::thread::spawn(move || {
                let aviso = match teste() {
                    Ok(texto) => texto.map(|t| Aviso::Feito(t.to_owned())),
                    Err(e) => Some(Aviso::Erro(format!("{e:#}"))),
                };
                ocupado.store(false, Ordering::Relaxed);
                if let Some(a) = aviso {
                    let _ = avisos.send(a);
                }
            });
        });
    });
}
