# ADR-0004: Виртуальная камера

- Статус: **Superseded** by [ADR-0009](0009-direct-cameras.md) (раньше Archived)
- Источники: [R-02](../research/R-02-rtc.md)

## Контекст

Эффекты исходящей собственной камеры (домен 2, см. PRODUCT.md) потребовали бы виртуальной камеры, видимой в Discord и др.

## Стоимость

- `MFCreateVirtualCamera`: Windows 11 only (build 22000+), только `SoftwareCameraSource`.
- Нужна COM media source DLL; регистрация в HKLM требует admin (даже при доступе CurrentUser).
- DLL загружается каждым клиентом камеры — риск стабильности.
- Нет Rust-примера (в windows-rs есть биндинги `IMFVirtualCamera`); референсы на C#/C++ (VCamSample, Microsoft Windows-Camera, MSI).
- OBS Virtual Camera — GPLv2: код нельзя заимствовать без последствий для лицензии.
- Softcam (MIT, DirectShow): MF-only приложения могут не видеть (unverified).

## Решение

**Не входит в MVP.** Возвращаемся после стабильного Overlay и Rooms-прототипа; потребует отдельного spike и решения об установщике с admin.
