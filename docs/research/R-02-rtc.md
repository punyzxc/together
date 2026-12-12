# R-02 RTC для будущих Together Rooms и виртуальная камера

## Варианты

| Вариант | Лицензия / условия | Кастомный UI | Примечания |
|---|---|---|---|
| LiveKit server + JS/Rust SDK | Apache-2.0 | свой UI; `publishTrack` принимает любой `MediaStreamTrack` | Cloud Build $0: 5,000 WebRTC min, 50 GB downstream, 100 concurrent; Ship $50/мес: 150k min, 250 GB. Нужен серверный JWT token endpoint, секрет не должен попадать в бинарник ([docs](https://docs.livekit.io/home/get-started/authentication/)). Self-host: порты 7880, 7881/TCP, 50000-60000 UDP, 5349 TURN/TLS, 443; нужны домен и сертификат |
| LiveKit Meet | Apache-2.0 | Next.js референс на LiveKit Components | не встраиваемая библиотека |
| Jitsi Meet IFrame API | Apache-2.0 | слабая (iframe) | self-host: 80/443 TCP, 10000 UDP; JaaS free 25 MAU |
| lib-jitsi-meet | — | низкоуровневый API для своего GUI | применимость unverified |
| mediasoup | ISC | — | только SFU для self-host; signaling/TURN/клиент пишутся самим |
| Daily | — | — | отброшен: цены не подтверждены |

- Data messages (LiveKit): reliable до 15 KiB, lossy ≤1300 B, topics, адресная доставка ([docs](https://docs.livekit.io/home/client/data/messages/)).
- Processors: https://github.com/livekit/track-processors-js (Apache-2.0).

## WebView2 / Tauri

- Событие WebView2 `PermissionRequested` существует; API обработчика разрешений в wry появился в 0.56.0 (по release notes); текущая версия wry в tauri 2.13 — 0.58.2 (см. R-03), т.е. оба номера корректны в своём контексте. Работа обработчика для camera/mic — unverified.
- Secure context для `getUserMedia` в Tauri — unverified.
- Canvas `captureStream` / insertable streams в WebView2 — unverified.

## Рекомендация

LiveKit (сначала Cloud free tier, маленький token endpoint); Jitsi — fallback. Сначала прототип в WebView2: разрешение камеры/микрофона, обработанный canvas-трек, round trip data message.

## Виртуальная камера

- `MFCreateVirtualCamera`: минимум build 22000, только `SoftwareCameraSource`, lifetime Session vs System; доступ CurrentUser без admin, но COM media source DLL должна быть зарегистрирована в HKLM с admin ([VCamSample README](https://github.com/smourier/VCamSample)).
- Microsoft sample `microsoft/Windows-Camera` Samples/VirtualCamera использует MSI.
- windows-rs имеет биндинги `IMFVirtualCamera`; примера на Rust нет.
- Softcam (MIT, DirectShow): приложения только на MF могут её не видеть (unverified).
- OBS obs-studio — GPLv2.
- Риски: повышение прав при установке, DLL загружается каждым клиентом камеры, только Win11, GPL при использовании кода OBS, нет Rust-референса.
