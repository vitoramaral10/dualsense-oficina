//! Som do controle pelo PipeWire, com as ferramentas que ele já instala (`pactl`, `pw-play`, `pw-record`).
use crate::controle::hid::esperar;
use anyhow::{Context, Result, bail, ensure};
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

const TAXA: usize = 48_000;
/// Leituras de 50 ms em estéreo de 16 bits.
const BLOCO: usize = TAXA / 20 * 4;
const FORMATO: [&str; 5] = ["--raw", "--rate", "48000", "--format", "s16"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lado {
    Esquerdo,
    Direito,
    Ambos,
}

/// Nome do nó do controle entre os `sinks` ou `sources`.
fn achar(tipo: &str) -> Result<String> {
    let saida = Command::new("pactl").args(["list", "short", tipo]).output().context("rodar o pactl (pacote libpulse)")?;
    ensure!(saida.status.success(), "o pactl falhou: {}", String::from_utf8_lossy(&saida.stderr).trim());
    no_do_controle(&String::from_utf8_lossy(&saida.stdout)).context("o áudio do controle não apareceu no sistema; reconecte o cabo")
}

fn no_do_controle(lista: &str) -> Option<String> {
    lista.lines().filter_map(|l| l.split('\t').nth(1)).find(|n| n.contains("DualSense") && !n.ends_with(".monitor")).map(str::to_owned)
}

fn reproduzir(alvo: Option<&str>, canais: &str, dados: &[u8]) -> Result<()> {
    let mut c = Command::new("pw-play");
    c.args(FORMATO).args(["--channels", canais]);
    if let Some(a) = alvo {
        c.args(["--target", a]);
    }
    let mut filho = c.arg("-").stdin(Stdio::piped()).stderr(Stdio::null()).spawn().context("rodar o pw-play (pacote pipewire)")?;
    let escrita = filho.stdin.take().context("abrir a entrada do pw-play")?.write_all(dados);
    let estado = filho.wait()?;
    escrita.context("enviar som ao pw-play")?;
    ensure!(estado.success(), "o pw-play falhou");
    Ok(())
}

/// Tom de um segundo e meio nos canais da frente; os de trás são os motores e ficam mudos.
#[expect(clippy::cast_possible_truncation, clippy::cast_precision_loss, reason = "amplitude abaixo de 16 bits e contagem pequena")]
fn tom(lado: Lado) -> Vec<u8> {
    let total = TAXA * 3 / 2;
    let mut dados = Vec::with_capacity(total * 8);
    for i in 0..total {
        // Entrada e saída suaves evitam o estalo.
        let borda = (i.min(total - i) as f32 / 480.0).min(1.0);
        let v = (14_000.0 * borda * (std::f32::consts::TAU * 700.0 * i as f32 / TAXA as f32).sin()) as i16;
        let e = if lado == Lado::Direito { 0 } else { v };
        let d = if lado == Lado::Esquerdo { 0 } else { v };
        for c in [e, d, 0, 0] {
            dados.extend(c.to_le_bytes());
        }
    }
    dados
}

pub fn tocar_tom(lado: Lado) -> Result<()> {
    reproduzir(Some(&achar("sinks")?), "4", &tom(lado))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Microfone {
    Mudo,
    /// O nível quase não variou: só chiado.
    SoChiado,
    Captou,
}

/// Compara o fundo com os trechos altos, em RMS por bloco de 50 ms.
fn avaliar(niveis: &[f32]) -> Microfone {
    let mut n = niveis.to_vec();
    n.sort_by(f32::total_cmp);
    let em = |por_cento: usize| n.get(n.len() * por_cento / 100).copied().unwrap_or(0.0);
    let (fundo, alto) = (em(10), em(95));
    if alto < 1.0 {
        Microfone::Mudo
    } else if alto > 60.0 && alto > fundo * 3.0 {
        Microfone::Captou
    } else {
        Microfone::SoChiado
    }
}

#[expect(clippy::cast_precision_loss, reason = "bloco de 4800 amostras")]
fn rms(bloco: &[u8]) -> f32 {
    let amostras: Vec<f32> = bloco.as_chunks::<2>().0.iter().map(|b| f32::from(i16::from_le_bytes(*b))).collect();
    let n = amostras.len().max(1) as f32;
    let media = amostras.iter().sum::<f32>() / n;
    (amostras.iter().map(|v| (v - media).powi(2)).sum::<f32>() / n).sqrt()
}

/// Como `read_exact`, mas desiste quando o som para de chegar: com o Bluetooth junto do cabo a captura abre e não anda.
fn ler_bloco(origem: &mut (impl Read + AsRawFd), bloco: &mut [u8], prazo: Duration) -> Result<()> {
    let mut lidos = 0;
    while lidos < bloco.len() {
        ensure!(
            esperar(origem, prazo)?,
            "o controle não está mandando som. Se ele também estiver no Bluetooth, desconecte e tente de novo"
        );
        match origem.read(&mut bloco[lidos..])? {
            0 => bail!("o pw-record terminou antes da hora"),
            n => lidos += n,
        }
    }
    Ok(())
}

/// Grava cinco segundos pelo controle, publicando o nível, e toca a gravação na saída padrão.
#[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "RMS de 16 bits cabe em u32")]
pub fn testar_microfone(nivel: &AtomicU32) -> Result<Microfone> {
    let mut filho = Command::new("pw-record")
        .args(FORMATO)
        .args(["--channels", "2", "--target", &achar("sources")?, "-"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("rodar o pw-record (pacote pipewire)")?;
    let mut saida = filho.stdout.take().context("abrir a saída do pw-record")?;
    let (mut tudo, mut niveis) = (Vec::new(), Vec::new());
    let mut bloco = vec![0; BLOCO];
    let leitura: Result<()> = (0..110).try_for_each(|i| {
        ler_bloco(&mut saida, &mut bloco, Duration::from_secs(3))?;
        // O primeiro meio segundo pega o estalo de abrir o microfone.
        if i >= 10 {
            let r = rms(&bloco);
            nivel.store(r as u32, Ordering::Relaxed);
            niveis.push(r);
            tudo.extend_from_slice(&bloco);
        }
        Ok(())
    });
    nivel.store(0, Ordering::Relaxed);
    let _ = filho.kill();
    let _ = filho.wait();
    if let Err(e) = leitura {
        return Err(e.context("a gravação parou"));
    }
    let veredito = avaliar(&niveis);
    if veredito == Microfone::Captou {
        reproduzir(None, "2", &tudo)?;
    }
    Ok(veredito)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn captura_parada_vira_erro_em_vez_de_travar() {
        let (mut le, mut escreve) = std::io::pipe().unwrap();
        let prazo = Duration::from_millis(20);
        escreve.write_all(&[1; 6]).unwrap();
        ler_bloco(&mut le, &mut [0; 4], prazo).unwrap();
        assert!(ler_bloco(&mut le, &mut [0; 4], prazo).unwrap_err().to_string().contains("não está mandando som"));
        drop(escreve);
        assert!(ler_bloco(&mut le, &mut [0; 4], prazo).unwrap_err().to_string().contains("terminou antes"));
    }

    #[test]
    fn microfone_e_julgado_como_nas_medicoes_reais() {
        let chiado: Vec<f32> = [20.0, 21.0, 22.0, 23.0, 24.0].repeat(20);
        let voz: Vec<f32> = [106.0, 145.0, 394.0, 748.0, 1421.0].repeat(20);
        for (nome, niveis, quer) in
            [("mudo", vec![0.0; 100], Microfone::Mudo), ("defeito", chiado, Microfone::SoChiado), ("voz", voz, Microfone::Captou)]
        {
            assert_eq!(avaliar(&niveis), quer, "{nome}");
        }
    }

    #[test]
    fn acha_o_controle_e_ignora_o_monitor() {
        let lista =
            "59\talsa_output.usb-Sony_DualSense.sink.monitor\tPipeWire\n60\talsa_input.usb-Sony_DualSense.source\tPipeWire\n61\toutro\tx";
        assert_eq!(no_do_controle(lista).as_deref(), Some("alsa_input.usb-Sony_DualSense.source"));
        assert_eq!(no_do_controle("61\toutro\tx"), None);
    }

    #[test]
    fn tom_de_um_lado_deixa_o_outro_e_os_motores_mudos() {
        let dados = tom(Lado::Esquerdo);
        assert!(dados.as_chunks::<8>().0.iter().all(|q| q[2..] == [0; 6]));
        assert!(dados.iter().any(|b| *b != 0));
    }
}
