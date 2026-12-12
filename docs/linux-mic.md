# Microfone com som estéreo no Linux

Pesquisa de 12/12/2026, feita em código e relatos públicos. **Nada foi testado por nós em hardware.** Só fatos do protocolo: não copiar código de projetos GPL.

Veredito: viável. Testadores dos PRs #888, #926 e #774 do LibrePods relatam funcionar com o AirPods Pro 3, com a saída sempre em A2DP.

## Protocolo (canal AAP, L2CAP PSM 0x1001)

- Antes: handshake, features e notificações (`src/aap/packet.rs`). Só iniciar depois do primeiro aviso de ouvido (op `06`), com ao menos um fone no ouvido.
- Iniciar: `04 00 04 00 58 00 00 00 09 00 00 01 82 00 00 00 04 96 00`
- Parar: `04 00 04 00 58 00 00 00 02 00 03 01`
- Áudio: começa com `04 00 04 00 58 00 01 00`; cabeçalho de 22 bytes; depois registros `[tempo u32 LE][tamanho u8][quadro AAC-ELD]`. Buffer de leitura de 4096 bytes.
- AAC-ELD mono, 480 amostras por quadro, sem SBR, config `F8 E6 30 00`. Abrir o decodificador em 48 kHz e tratar a saída como **64 kHz** (cerca de 133 quadros/s).
- Estado do microfone (confiança média): mensagem `0E`, endereço de 6 bytes e um byte de estado; bit `0x20` = transmitindo.

## Linux

- Socket L2CAP SEQPACKET sem root (crate `bluer`), segurança Medium antes de conectar.
- Abrir o canal antes do A2DP pode impedir o A2DP (LibrePods #799): esperar a placa de áudio ou chamar `ConnectProfile` com o UUID `0000110b-…`.
- Decodificar com o `libavcodec` do sistema (decodificador `aac`, FFmpeg 5.1+). O Ubuntu 22.04 traz o 4.4, que não serve.
- Microfone: stream do crate `pipewire` com `media.class=Audio/Source`, mono 64 kHz, sempre presente; silêncio nas falhas.
- WirePlumber 0.5: `wpctl settings bluetooth.autoswitch-to-headset-profile false` (vale para todos os headsets; restaurar ao desconectar). No 0.4: `bluetooth_policy.policy["media-role.use-headset-profile"] = false`.

## Riscos

- Atraso estimado de 130 a 200 ms.
- Ao parar, o som pode sair de um lado só até suspender e retomar a saída. Manter o microfone ligado por uns 60 s depois do último app.
- O fone pode não mandar pacotes no silêncio: falta de pacotes não é erro.
- Uma atualização de firmware pode mudar tudo.

## Teste mínimo no PC com Linux, antes de construir

1. Fones no ouvido, Bluetooth do iPhone desligado, música tocando.
2. Sonda própria: abrir o canal, iniciar, contar os quadros por 30 s. Esperado: cerca de 133/s falando.
3. `pactl list cards` deve mostrar `a2dp-sink` o tempo todo.
4. Decodificar o gravado e ouvir em tom normal a 64 kHz.
5. Parar e conferir som nos dois lados com `speaker-test -c2 -t wav`.
