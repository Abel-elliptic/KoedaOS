# KoedaOSの構成

## 技術者向けの概要

KoedaOSは、**Debian 13(trixie、amd64)のバイナリパッケージから組み立てた、Chromium専用のイミュータブルなLinuxディストリビューション**である。独自カーネルのOSでも、ChromiumOSの派生でもない。Debianとは別のプロジェクトで、Debianの公認は受けていない。

`mmdebstrap`(minbase、Recommendsなし)で必要なパッケージだけを集め、自作のRustプログラムと設定を重ねて不要なファイルを削り、1つのsquashfsにする。同梱するDebianのパッケージにはパッチを当てず、再ビルドもしていない。

| 層 | 採用したもの | 由来 |
| --- | --- | --- |
| カーネル | Linux 6.12.123 | Debianの署名済みバイナリ。使わないモジュールは削除 |
| 起動 | shim → GRUB 2.12 → initramfs-tools(ルートのマウント処理は自作) | Debian。32ビットUEFIとBIOS用のGRUBは、組み立て時に生成(署名なし) |
| ユーザーランド | glibc 2.41、systemd 257 | Debian |
| 画面 | Wayland。labwc 0.8.3(wlroots 0.18)、Mesa 25.0 | Debian |
| ブラウザ | Chromium 156 | Debianのセキュリティ更新版 |
| 日本語入力 | fcitx5 5.1、Mozc 2.29 | Debian |
| 通信 | iwd、systemd-networkd、systemd-resolved、BlueZ、nftables | Debian |
| シェル・管理 | koedad、koeda-ui(Slint)、koeda-panel | **自作(Rust)** |

- **ルート**: 読み取り専用のsquashfsに、tmpfsを上書き層としたoverlayfsを重ねる。変更は再起動で消える
- **永続データ**: LUKS2(argon2id)上のext4。AES命令のないCPUではAdiantumを使う
- **更新**: A/B方式のイメージ差し替え。ed25519で署名を検証し、起動に失敗したら前の側へ戻る。**aptとdpkgは削除してあり、パッケージ単位の更新はできない**。Debianの修正を取り込むには、イメージを作り直して配る
- **権限の分離**: Chromiumは専用のUIDとsystemdのサンドボックスで動き、Waylandのsecurity-contextで特権プロトコルを遮断する。管理者権限の処理はkoedadに集め、UNIXソケットの`SO_PEERCRED`で接続元を確かめる
- **GPU**: 描画の支援が効くのはIntelだけ。AMDとNVIDIAのドライバーは入れていない
- **Secure Boot**: 64ビットUEFIではDebianの署名済みshimを使う。検証はカーネルとそのモジュールまでで、initramfsとsquashfsは起動時に検証しない(dm-verityは未使用)
- **ライセンス**: 自作部分はGPL-3.0。Wi-Fiなどの非自由ファームウェアを含む

以上の版は1.0.2のもの。全パッケージと版の一覧は、OS内の`/usr/share/koeda/packages.tsv`にある。

## 考え方

- **ブラウザ以外を持たない。** 印刷、カメラ、アプリの追加、パッケージ管理は入れない
- **大きな部品は作らず、選んで削る。** カーネルとブラウザは、Debianが修正を続けているものを使う
- **つなぐ部分だけを自作する。** PIN、設定、保存、導入、更新、画面下の帯をRustで書いた
- **ブラウザは乗っ取られうるものとして扱う。** 管理機能から切り離し、別の利用者の権限で動かす

## 全体像

```mermaid
flowchart TB
  subgraph web["利用者 web(隔離)"]
    B["Chromium"]
  end
  subgraph koeda["利用者 koeda(通信なし)"]
    P["koeda-panel<br/>下の帯・ロック・起動時間"]
    U["koeda-ui<br/>初期設定・PIN・設定"]
    L["labwc<br/>画面の土台"]
    I["fcitx5 + Mozc<br/>日本語入力"]
  end
  subgraph root["管理者権限"]
    D["koedad<br/>保存・導入・更新・機器の設定"]
    S["systemd・iwd・BlueZ・nftables"]
  end
  K["Linuxカーネル"]
  B -->|"制限つきのWayland"| L
  P --> L
  U --> L
  I --> L
  P -->|"UNIXソケット"| D
  U -->|"UNIXソケット"| D
  D --> S
  S --> K
  D --> K
  L --> K
  B --> K
```

ブラウザからkoedadへの経路はない。koedadは接続元の利用者を確かめ、`koeda`と管理者以外を断る。

## 自作した部分

| 名前 | 役割 | 場所 |
| --- | --- | --- |
| koedad | 管理者権限が要る処理を一手に引き受ける常駐プログラム | `crates/koedad` |
| koeda-ui | 初期設定、PIN入力、設定の画面(Slint)。使うときだけ動く | `crates/ui` |
| koeda-panel | 画面下の帯、ロック、起動時間の制御、ブラウザ用の接続口 | `crates/panel` |
| koeda-common | 通信の形式、設定、起動時間と祝日の計算 | `crates/common` |

Rustのほかは、組み立て用のシェルスクリプト(`build/`)と、各部品の設定ファイル(`rootfs/`)。

## 使っている主な部品

| 役割 | 部品 |
| --- | --- |
| 基盤 | Debian 13のパッケージ、systemd |
| 画面 | labwc、swaylock、swayidle、Mesa |
| ブラウザ | Chromium |
| 文字入力 | fcitx5、Mozc |
| 通信 | iwd、systemd-networkd、systemd-resolved、BlueZ(初期状態は無効)、nftables |
| 保存 | cryptsetup(LUKS2)、ext4、squashfs、overlayfs、zram |
| 起動 | shim、GRUB |

## 電源を入れてからブラウザが開くまで

1. GRUBが、使う側(AかB)を選んでカーネルを読み込む
2. 初期処理(`rootfs/usr/share/initramfs-tools/scripts/koeda`)が、読み取り専用のシステム領域を開く。変更はメモリ上だけに書かれ、電源を切ると消える
3. koedadが設定を読み、キーボードと時刻を整える
4. labwcが画面を出し、koeda-uiがPINを求める
5. PINが合うと、koedadが保存領域を解錠する
6. koeda-panelが帯とブラウザ用の接続口を用意し、koedadに準備完了を伝える
7. koedadがChromiumを起動する

## ディスクの使い方

| 区画 | 大きさ | 中身 |
| --- | --- | --- |
| 1 | 約1MB | BIOS用の起動プログラム |
| 2 | 256MB | UEFI用の起動プログラム、カーネル、設定(言語や起動時間など) |
| 3 | 1280MB | システムA(読み取り専用) |
| 4 | 1280MB | システムB(更新用) |
| 5 | 残り全部 | 保存領域(暗号化)。ログイン情報、ダウンロード、Wi-Fiのパスワードなど |

4と5は、PINを決めたときに作る。「保存せずに試す」では作らず、5の代わりにメモリを使う。

区画2は暗号化していない。

## 更新

1. 1日1回、配布元の一覧を確かめる
2. 一覧の署名(ed25519)を確かめ、古い版への差し替えは断る
3. 使っていない側に書き込み、読み直して中身を照合する
4. 次の起動で新しい側を1回だけ試す。ブラウザを出せるところまで進めば正式に切り替え、進まなければ次の起動で元に戻る

公開鍵(`build/keys/update.pub`)は1.0.2から入っている。1.0.1以前には更新が届かない。配布元は、公開リポジトリの「最新」のリリースなので、非公開のままや「pre-release」では届かない。

## 1GBで動かすための工夫

- RAMの2倍までの圧縮メモリ(zram)を先に使い、あふれた分だけ暗号化領域の1GBのスワップへ逃がす(空きが4GB以上あるときだけ作る)
- RAMが2GB未満なら、Chromiumの低メモリ用の設定を使う
- 使っていないタブを休ませる
- メモリが尽きたら画面側は残し、重いタブだけを終わらせる
- GPUの支援がない機器では、画面の土台をCPU向けの描き方に切り替える

## 守り

| 狙い | 方法 |
| --- | --- |
| ブラウザの乗っ取りを広げない | 専用の利用者、管理機能への経路なし、画面の撮影や他の窓への入力の禁止。Chromium自身の隔離も有効なまま |
| 盗まれても読まれない | 保存領域をLUKS2で暗号化。PINを間違えるほど待ち時間が延びる(最長5分) |
| 外から入られない | 外からの接続をすべて断る。待ち受ける機能を置かない |
| システムを書き換えられない | 読み取り専用のシステム、署名のないカーネル部品の拒否、setuidのプログラムなし |

残る弱点は[検査結果](test-report.md#残る弱点)にまとめた。とくに、起動時にシステム領域の改ざんは検査していない。

## ブラウザを自作しない理由

同じ公開シートを1枚開いたときのメモリ(PSS)を、この作業環境で比べた。画面は1280×690、表示から約40秒後の値。

| ブラウザ | 合計 | うちシートを動かす部分 |
| --- | --- | --- |
| Chromium系(Chrome for Testing 159) | 527〜653MB | 約240〜260MB |
| 同じエンジンで、窓やタブの部品がない版(headless shell) | 325〜389MB | 約230〜260MB |
| 別のエンジン(WebKitGTK 2.52)だけの簡易ブラウザ | 901〜923MB | 約770〜800MB |

- 同時に測った回では、窓やタブの部品がない版との差は約140MB。同じエンジンに薄い画面を付けた場合に減らせる、おおよその上限になる。実用にはタブや警告画面が要るので、実際に減る量はこれより小さい
- 合計は、同時に動かしたほかのブラウザと共有した分だけ小さく出る。各1〜2回の計測で、KoedaOSの中での値ではない
- WebKitGTKは画面の付かない簡易版でもChromiumより多かった。ただしCPUでの描画など条件の影響は切り分けていない
- エンジンから自作した場合のメモリは、作っていないので分からない

採用しない決め手は、メモリより次の2点。

- Googleは、[アプリに埋め込まれたブラウザなどからのログインを止めることがある](https://support.google.com/accounts/answer/7675428?hl=en)。ログインできなければ、業務のシートを開けない
- Chromeは[毎週、安定版に脆弱性の修正を配っている](https://chromium.googlesource.com/chromium/src/+/HEAD/docs/process/release_cycle.md)。独自版では、これに追いつく作業を続ける必要がある
