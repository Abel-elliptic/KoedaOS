<p><img src="branding/logo.svg" alt="koeda" width="260"></p>

# KoedaOS

ブラウザを開くことだけに絞った、超軽量のOSです。RAM 1GBのスティックPCでGoogleスプレッドシートを見られることを目標にしています。

**名前の意味**: 小枝。幹(大きなOS)から余分な枝葉を落とし、軽い一本だけを残す、という考えです。細長いスティックPCの形にも重ねています。

## できること

- 電源を入れてPINを入力すると、すぐブラウザ(Chromium)が開く。Googleのログインは保持される
- 日本語入力(Mozc)、Wi-Fi、Bluetooth(初期状態は無効)、音量、画面、時刻、言語の設定
- ファイルのダウンロードとアップロード、USBメモリの読み書き
- 保存内容の暗号化、画面ロック、署名つき更新(失敗したら自動で前の版に戻る)

印刷、カメラ、マイク、ほかのアプリは入っていません。

## 必要なもの

| 項目 | 条件 |
| --- | --- |
| CPU | 64ビットのIntel系。**32ビット専用CPUでは動かない** |
| メモリ | 1GB以上 |
| 保存先 | 4GB以上のUSBメモリ。内蔵に入れる場合は内蔵側も4GB以上 |
| 起動方式 | BIOS、64ビットUEFI(Secure Boot可)、32ビットUEFI(Secure Bootは切る) |

Wi-Fi、音、画面表示が動くかは機種によります。まず「保存せずに試す」で確かめてください。動作を確認した実機はまだありません。

## 使い方

1. イメージ(`koedaos-*.img`)を[balenaEtcher](https://etcher.balena.io/)や`dd`でUSBメモリに書き込む。USBメモリの中身は消える
2. 機器にUSBメモリを挿し、起動メニューからUSBを選ぶ
3. 言語とキーボードを選び、「保存せずに試す」で動作を確かめる
4. 問題がなければ「この機器に入れる」か「このUSBに保存して使う」を選ぶ。**「この機器に入れる」を選ぶと、内蔵のWindowsなどはすべて消える**

| 操作 | キー |
| --- | --- |
| 日本語入力の切り替え | 半角/全角、またはCtrl+Space |
| 設定 | 左下の「設定」、またはWindowsキー+I |
| 画面ロック | Windowsキー+L |

PINを忘れると、保存した内容は取り戻せません。

## 作り方

Debian系のLinuxでroot権限が必要です。

```sh
apt-get install mmdebstrap squashfs-tools gdisk mtools dosfstools grub-common grub-pc-bin grub-efi-ia32-bin
cargo build --release
build/base.sh             # Debianの部品を集める
build/rootfs.sh release   # OS本体
build/image.sh release    # out/release/koedaos-1.0.0.img
```

更新を配るには署名鍵が必要です。`build/release.sh keygen <リポジトリの外の保存先>`で作り、イメージを作り直してください。鍵がない版では、OSの更新機能は働きません。

試験は、`release`を`dev`に変えて作ったイメージに対して`tests/run.py <作業フォルダ> <試験名>`で行います。**`dev`版は管理者用の入口が開いているので、配布しないでください。**

## 文書

- [要件](docs/requirements.md)、[検査結果(速度・脆弱性)](docs/test-report.md)、[ブラウザのメモリ実測](docs/browser-memory-report.md)、[ロゴと壁紙](branding/README.md)

## ライセンス

自作部分はGPL-3.0です。同梱するDebianのパッケージ、フォント、写真は、それぞれのライセンスに従います。
