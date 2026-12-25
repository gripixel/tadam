# tadam

> Global hotkey → text for Linux on Wayland (built for KDE Plasma). Press a shortcut, get the whole text wherever the cursor is. Rust, evdev + ydotool.

Bir kısayola basıyorsunuz, tanımladığınız metin imlecin olduğu yere geliyor. Adres, fatura bilgisi, sık gönderdiğiniz mesaj, yapay zekaya verdiğiniz talimat gibi tekrar tekrar yazılan şeyler için.

![tadam penceresinin temsili çizimi: kısayollar ve karşılarındaki metinler](assets/ekran-temsili.jpg)

*Temsili çizim. Yazılar programdan, kayıtlar örnek.*

## Güvenlik

tadam klavyeyi `/dev/input` üzerinden okur, çünkü Wayland bir programın başka pencerelere basılan tuşları görmesine izin vermiyor. Bunun için kullanıcınızı `input` grubuna eklemeniz gerekir. **Bu gruptaki kullanıcının çalıştırdığı her program bütün tuşları okuyabilir.** Ortak kullanılan bilgisayarda yapmayın.

Metinler ayar dosyasında açık durur, şifre koymayın.

## Kurulum

[Rust](https://rustup.rs) gerekir. Debian için:

```bash
sudo apt install ydotool wl-clipboard pkg-config libwayland-dev libxkbcommon-dev
sudo usermod -aG input $USER      # sonra oturumu kapatıp açın
git clone https://github.com/gripixel/tadam.git
cd tadam
cargo build --release
install -Dm755 target/release/tadam target/release/tadam-daemon -t ~/.local/bin
install -Dm644 assets/tadam.desktop -t ~/.local/share/applications
```

Sonra menüden **Tadam**'ı açın. *Daemon başlat* arkadaki servisi çalıştırır, *Sistem açılışında otomatik başlat* her oturumda kendiliğinden açar.

## Ayar dosyası

`~/.config/tadam/tadam.toml`. Pencereden de elle de düzenlenir, kaydedince hemen geçerli olur.

```toml
[settings]
mode = "paste"            # paste: panoya koyup yapıştırır · type: tuş tuş yazar
restore_clipboard = true  # yapıştırdıktan sonra panonuzu geri getirir

[[entries]]
id = "adres"
name = "Adres"
trigger = "Ctrl+Alt+A"    # Ctrl/Alt/Shift/Meta + harf, rakam, F1-F24, Enter, Space…
text = "Örnek Mah. No: 1\n00000 Antalya"
```

`Ctrl+V` ve `Ctrl+Shift+V` kısayol olarak seçilemez, tadam metni bunlarla yapıştırıyor.

## Bilinmesi gerekenler

- Tuşlar yalnız okunur, engellenmez. Seçtiğiniz kısayol açık olan programda da bir iş yapıyorsa ikisi birden çalışır.
- Yeni takılan klavye yaklaşık 2 saniyede tanınır.
- KDE Plasma'da, Wayland oturumunda kullanıldı. Başka masaüstünde denenmedi.
- Durum: `busctl --user call tr.md.tadam /tr/md/tadam tr.md.tadam.Daemon Status`

MIT lisansı.
