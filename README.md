# OpenBuds

App de bandeja para usar os **AirPods Pro 3 no Windows 11**. Código aberto (MIT).

> Projeto independente, **sem vínculo com a Apple**. AirPods é marca registrada da Apple Inc.

<p><img src="docs/screens/janela.png" width="640" alt="Janela, tema escuro"></p>
<p><img src="docs/screens/janela-clara.png" width="440" alt="Janela, tema claro"> <img src="docs/screens/som.png" width="190" alt="Painel da bandeja"></p>

## O que faz

| Sem nada além do app | Só com a ponte de controle (WPods) |
| --- | --- |
| Bateria dos fones e do estojo (de 10 em 10%) | Bateria exata |
| Conectar e desconectar do PC | Modo de ruído e Áudio Adaptável |
| Pausar ao tirar do ouvido ou ao desconectar; volume ao conectar | Percepção de conversa, volume personalizado |
| Modo de chamada do Windows | Haste, microfone, volume dos tons e demais ajustes do fone |
| Sons de fundo: chuva, oceano, riacho e ruídos | |
| Cartão com as baterias ao abrir o estojo, aviso de bateria fraca | |
| Atalho Ctrl + Alt + Shift + B para conectar e desconectar (desligado de fábrica) | |

O Windows não deixa apps comuns abrirem o canal de controle dos AirPods. O WPods é um app à parte
que abre esse canal; o OpenBuds só conversa com ele. Sem ele, esses ajustes aparecem desabilitados.

**Modo de chamada:** desligado, o som continua estéreo nas chamadas, mas o microfone dos AirPods
deixa de funcionar neste PC. O Windows pode pedir permissão de administrador só para essa mudança.

**Conectar sozinho a este PC** (em Ajustes) vem desligado: se o Windows ou o fone se conectarem sem um clique em
Conectar no OpenBuds, ele desfaz a conexão. Ligado, o app não interfere.

Com o WPods instalado, deixe o programa dele fechado e fora da inicialização: o fone aceita um app de cada vez, e o
OpenBuds só precisa do serviço.

## Usar

Baixe o `OpenBuds.exe` em [Releases](https://github.com/edsuuu/OpenBuds/releases/latest) e abra. O app
não tem assinatura digital paga, então o SmartScreen do Windows pode avisar na primeira vez.

> **Versão inicial.** Ler a bateria e a conexão já foi conferido com um AirPods Pro 3. Conectar pelo botão, pausar ao
> tirar do ouvido ou ao desconectar, o volume ao conectar, o cartão do estojo, o aviso de bateria fraca, o modo de
> chamada e a ponte de controle ainda não foram testados no fone.

O ícone fica na bandeja: clique nele para o painel rápido; o botão direito conecta, desconecta e troca o modo de ruído. Pelo atalho (ou por Abrir, no botão direito)
ele abre como uma janela normal; fechar a janela deixa o app na bandeja. Em **Ajustes > Aplicativo** dá para instalar no computador, iniciar com o Windows e
escolher se ele se atualiza sozinho.

## Desenvolver

```powershell
cargo run -- --open --pinned --debug            # painel aberto, sem fechar ao perder o foco
cargo run -- --snapshot out --lang pt-BR        # todas as telas em PNG, sem tocar no fone
cargo test
```

Os textos ficam em `locales/` (pt-BR e en, com as mesmas chaves).

## Créditos

O som de chuva vem de [Light Rain, Distant Thunder](https://freesound.org/people/kvgarlic/sounds/349454/), de kvgarlic
(CC0), [pelo Wikimedia Commons](https://commons.wikimedia.org/wiki/File:Light_Rain_Distant_Thunder_July_5th_2016.wav).
O trecho foi limpo, emendado em círculo e comprimido.
