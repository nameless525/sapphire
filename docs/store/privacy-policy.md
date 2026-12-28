# The game's privacy policy (draft)

- **Status:** a draft for the maintainer (M4 S5, 2026-11-10). Nothing here is published. Every store asks for a policy at a public URL, even for a game that collects nothing: Apple ("App information", read 2026-11-10), Google Play (User Data policy, read 2026-11-10) and Steam's store page all link one. Apple and Play also want it reachable inside the game (App Review Guideline 5.1.1(i); Play's User Data policy): the settings' Privacy policy page shows what the game collects and the policy's address, `privacy-url` in the game's strings, which the maintainer sets to where this policy is hosted (M4 Z3b; [apple.md](apple.md#owed-to-the-maintainer), item 4). Its words summarize the English and Japanese below, so a change here changes them too.
- **What the maintainer fills in:** the bracketed names. The game's name is S1's placeholder until the maintainer chooses one (m4-plan §7, "The identity").
- **The Japanese** is a draft for a native reader's review (m4-plan §7, "People").

## Why "collects nothing" holds

Each claim below was checked against the tree at S5's base (m4-stack-s4, 2026-11-10), and again by M4 Z3b at d8b621cc (2026-11-11), after P4 and F1 landed. If any of these change, so must the policy, the App Store's privacy answers ([apple.md](apple.md#app-privacy)) and Play's data safety form ([google-play.md](google-play.md#data-safety)).

| Claim | Checked in |
|---|---|
| The shipped game makes no network connection but a patch check. | Since M4 P4 the game links `sapphire_patch`'s HTTP client (ureq over rustls), which it uses only to check `platform/patch.toml`'s host, and only when one is named: today none is, so a store build opens no socket (`game_app::options`). No other crate in `game/` or the runtime's `crates/` that the game links opens one. The live link (`sapphire_livelink`) is behind the `dev` feature, which no store package builds. |
| Crash reports stay on the device. | `sapphire_crash`'s crate docs ("What a report holds"): reports are written to the player's directory and pruned to the newest 8 runs; uploading was removed in 2026-10 and nothing sends them. They hold what reading a crash needs and keep the player out where the crate writes them (M4 Z3d): no environment, the home directory written `~` in panic reports and its user name masked in minidumps. A minidump still lists paths outside the home directory, and its memory may hold whatever names the player another way. On Android 12 and later the activity also keeps the system's own tombstone of a native crash, copied as it is, with nothing masked; it's pruned with its run's reports. Since neither leaves the device, that isn't collection. If a crash upload is ever added, this row and the policy change with it. |
| Saves and settings stay on the device. | `sapphire_save` and `game_ui::menus::settings` write under the platform's user directory. Android's manifest turns cloud backup off (`allowBackup="false"`), and its transfer rules move only the user directory. |
| No tracking, no advertising, no analytics, no third-party SDK that collects. | The privacy manifest (`platform/ios/PrivacyInfo.xcprivacy`): `NSPrivacyTracking` false, no collected data types, no tracking domains. No SDK of that kind is a dependency (`Cargo.lock`, `platform/android/app/build.gradle.kts`). |
| Playtest sessions are only in playtest builds. | M4 F1, landed: sessions are kept by `sapphire_playtest`, a `dev_only` crate that only `game_app --features playtest` links, so a store build has none. They're local files, brought back over a cable by `xtask playtest pull`. |
| Optional voice packs. | The [checked-in host](../../platform/patch.toml) is empty, disabling update checks and voice downloads. With a configured host, a player can [confirm a missing voice pack](../../game/game_app/src/voice.rs) in Settings. This requests that pack separately from the automatic update check. The host can see the requested file. |
| Photo mode saves a local PNG on request. | [Photo mode](../../game/game_flow/src/photo.rs) writes to the [app’s picture folder](../../crates/sapphire_platform/src/pictures.rs), under Pictures on desktop or in the app container on mobile. The game also tries to add a mobile copy to Photos (iOS add-only permission) or the Android gallery. If that fails, the private file remains. The game does not upload pictures. |
| A patch download, once a host is named, sends no identifier. | `sapphire_patch::http`: one HTTP GET per file of the release, with a `Range` header for the bytes it lacks. ureq 3.5.1 adds `Host`, `User-Agent: ureq/3.5.1` and `Accept: */*`, and no cookie (read from its source, 2026-11-10). No account, device ID or setting is sent. M4 P4 linked it into the game; `game_app`'s build script takes only an `https://` host. |

**The one condition:** the patch host, like any web server, sees the device's IP address with each request. Apple doesn't count an IP address that's used to answer the request and not kept ("App privacy details on the App Store", read 2026-11-10), but it does count one that's logged and stored. Play counts approximate location inferred from an IP address (Play's data safety help, read 2026-11-10). So "collects nothing" stays true only if the maintainer's host keeps no access logs, or keeps none that identify a device after the request is answered. That is the maintainer's choice of host (m4-plan §7, item 4), and the policy below states it as a condition to confirm.

## English

> **Privacy policy for [Game name]**
>
> Last updated: [date]
>
> [Game name] is made by [developer name]. This policy says what the game does with information about you. In short: it collects nothing.
>
> **What we collect.** Nothing. The game has no account, no sign-in, no advertising, no analytics and no tracking. It doesn't send us, or anyone else, any information about you or your device.
>
> **What stays on your device.** The game keeps your save, your settings and, if the game ever crashes, a crash report, in its own folder on your device. Crash reports are never sent anywhere; the game keeps the latest few and deletes older ones.
>
> **Pictures.** Photo mode saves pictures you take in the game’s picture folder. On phones the game also tries to add a copy to Photos or the gallery. If access is denied, the private copy remains. The game never uploads pictures. Pictures outside the app may remain after you uninstall it.
>
> **Updates.** [Leave out this paragraph until `platform/patch.toml` names the game's update host.] The game may check [update host] automatically for content updates. It also requests a missing voice pack if you confirm the download in Settings. To do this, it asks for the update's files, naming only which parts of them it needs. It sends no identifier, account or information about you. Like any website, the server that answers sees your device's internet address; [developer name] keeps no record of it after the request is answered.
>
> **The store you got the game from.** Apple, Google or Valve may collect information under their own privacy policies, for example when you buy or download the game, or if you choose to share crash reports with developers in your device's settings. Their policies apply to that.
>
> **Children.** The game isn't directed at children under 13, and it collects nothing from anyone of any age.
>
> **Changes.** If this policy changes, the new version will be posted here with a new date.
>
> **Contact.** [contact address]

## 日本語（草稿、ネイティブの確認待ち）

> **[ゲーム名] プライバシーポリシー**
>
> 最終更新日：[日付]
>
> [ゲーム名] は [開発者名] が制作しています。このポリシーでは、ゲームがお客様の情報をどう扱うかを説明します。要点：ゲームは情報を一切収集しません。
>
> **収集する情報** ありません。アカウント、ログイン、広告、分析、トラッキングはありません。お客様やお使いの端末に関する情報を、当方にも第三者にも送信しません。
>
> **端末に保存されるもの** セーブデータ、設定、そしてゲームが異常終了した場合のクラッシュレポートを、端末内のゲーム専用フォルダに保存します。クラッシュレポートはどこにも送信されません。新しいものを数件だけ残し、古いものは削除します。
>
> **写真** フォトモードで撮影した画像は、ゲームの画像フォルダに保存されます。スマートフォンでは、写真アプリまたはギャラリーにもコピーを追加します。アクセスを許可しない場合も、ゲーム内の画像は残ります。ゲームが画像をアップロードすることはありません。ゲームをアンインストールしても、アプリ外の画像は残ることがあります。
>
> **アップデート** [`platform/patch.toml` にアップデートの配信元を設定するまで、この段落は載せません。] ゲームは [アップデートの配信元] にコンテンツの更新を自動的に確認することがあります。また、設定画面でダウンロードを承認した場合に限り、未取得の音声パックをリクエストします。その際は、必要なファイルとその範囲だけを指定して取得します。識別子、アカウント、お客様に関する情報は送信しません。一般的なウェブサイトと同じく、応答するサーバーには端末のインターネットアドレスが届きますが、[開発者名] は応答後にその記録を残しません。
>
> **ゲームを入手したストア** Apple、Google、Valve は、ゲームの購入やダウンロードの際、または端末の設定で開発者へのクラッシュレポート共有を選んだ場合などに、それぞれのプライバシーポリシーに基づいて情報を収集することがあります。その扱いには各社のポリシーが適用されます。
>
> **お子様について** 本ゲームは13歳未満のお子様を対象としていません。また、年齢にかかわらず、どなたからも情報を収集しません。
>
> **変更について** このポリシーを変更する場合は、新しい日付とともにこのページに掲載します。
>
> **お問い合わせ** [連絡先]
