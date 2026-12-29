<img src="pictures/icon.png" width="96" alt="A moth on a red page">

# Papermoth

[![Listed on Rustyard](https://rustyard.store/badge.svg)](https://rustyard.store/apps/papermoth/)

A free PDF editor with no account and nothing uploaded: your files stay on your computer. It works the way Acrobat
used to, with everything in the menus and on small toolbars, and nothing between you and the page. For Mac, Windows,
Linux and the browser. No subscription, no cloud, no adverts, and it never needs the internet.

**[Download Papermoth](https://github.com/CosmicSharts/Papermoth/releases/latest)** and pick the file for your computer:

| Computer | File |
| --- | --- |
| Mac, Apple or Intel | `Papermoth-…-Mac.dmg` |
| Windows | `Papermoth-…-Windows.zip` |
| Windows on ARM, such as Snapdragon laptops | `Papermoth-…-Windows-ARM64.zip` |
| Linux | `Papermoth-…-Linux.tar.gz` |
| Linux on ARM64 | `Papermoth-…-Linux-ARM64.tar.gz` |
| Any, in the browser | `Papermoth.html` |

![The classic look](pictures/classic.png)

Change the words and pictures on a page, fill in and make forms, sign, comment, combine, compare, redact, scan
paper, recognize text, and turn PDFs into Word, Excel or web pages and back. If you prefer one toolbar and a list
of tools, switch to the modern look in View > Look.

![The modern look, changing words on a page](pictures/modern.png)

This is version 0.1, and it is young. Keep a copy of files that matter. If something goes wrong, please open an issue
and say what you did.

## Starting it for the first time

Papermoth is not registered with Apple or Microsoft, so both ask once whether you trust it.

- **Mac:** open `Papermoth-…-Mac.dmg` and drag Papermoth to Applications. Open it; when the Mac refuses, go to System
  Settings > Privacy & Security, scroll down and press **Open Anyway**.
- **Windows:** unpack the zip file and start `papermoth.exe`, or run `Install Papermoth.cmd` to have it in the
  Start menu. If a blue window appears, press **More info**, then **Run anyway**. No administrator needed.
- **Linux:** unpack the file and start `papermoth`, or run `./install.sh` to have it in the list of
  programs.
- **Browser:** double-click `Papermoth.html`. It is one file and works without the internet. Files stay on your
  computer.

## Finding your way

- **Cmd+K** (Ctrl+K on Windows and Linux) finds any tool: type what you want to do.
- Click a tool to use it once. Double-click to keep it until you press Escape.
- **Save** saves to the same file. The first time a file is changed, its original is kept as a backup.
- Panels at the left stay shut until you open them, and Papermoth remembers page, zoom and window.
- Every key can be changed: Help > Keyboard Shortcuts.

| To do this | Go here |
| --- | --- |
| Change how the window looks | View > Look: Classic (menus and small toolbars) or Modern (one toolbar, a list of tools at the right). Dark Window works in both |
| Move a text box, or several things at once | In Edit, click the frame around the words, or press Escape while writing in it, then use the arrow keys (Shift for larger steps) or drag. Shift-click others, or drag around them, to move them together |
| Change the size of a text box | Click the words in Edit, then pull a side or corner; the words run anew in the new width. The small square with four arrows moves the box. Undo takes it back |
| Change words or pictures on a page | Edit on the toolbar (Cmd+E), then click the words or the picture |
| Change words everywhere | Edit > Find and Replace |
| Scan paper | Scan on the toolbar, or Cmd+Shift+S |
| Make a scan searchable | Document > Recognize Text |
| Sign by hand | Sign on the toolbar > My Signatures |
| Sign with a certificate | Sign on the toolbar > Sign Document |
| Remove words for good | Tools > Redaction > Search and Redact, then Apply Redactions |
| See what a file gives away | Document > Examine and Clean Document |
| Make a file smaller | File > Reduce File Size: shows size and quality first |
| Reorder pages, or move them to another file | drag them in the Pages panel |
| See what changed between two files | Document > Compare Documents |
| Have it read aloud | View > Read Out Loud |

## What it does not do

- It does not save as PDF/A, make a PDF from a web address, check spelling, or sign with a smart card or an ID
  from the Mac's keychain.
- Forms made with Adobe's old LiveCycle (XFA) cannot be filled in; Papermoth says so when it opens one.
- Small programs inside PDF files are never run. Ready-made sums, dates and number formats work.
- The browser version cannot reach a scanner (it takes photos of pages instead) or recognize text, and shows Chinese, Japanese, Korean and Arabic letters only when the file
  brings its own fonts.

## From the command line

`papermoth-cli` does the same work for scripts and long lists of files: join, split, convert, shrink, stamp, number,
compare, protect and more. Run it without anything to see the list.

## Say thank you

Papermoth is free, and every part of it works whether you pay or not. If it's useful to you, you can
**[pay what you like for it by card](https://buy.stripe.com/7sY9AU05e2sGfv57ge6g801)**. The payment page is run by Stripe
and shows the name Taleform, so you know you are in the right place.

Or with crypto. Please send only the coins named, on the network named; anything else may be lost.

| Network | Coins | Address |
| --- | --- | --- |
| Bitcoin | BTC | `bc1q486jkaep9cjgvyp7rwn0g5f9r0zcdqcfcv67ht` |
| Ethereum | ETH, USDT (ERC-20) | `0x90183D6908d71e5cBDe53da3AD175Ae2974378Ef` |
| Tron | TRX, USDT (TRC-20) | `TVHN8NK5Yc2WmqJWqx2hpYbt5vsA9wmDe5` |
| BNB Smart Chain | BNB | `0x69fAdeaa2Bb606c4B4161ff9DC466eb43B170519` |
| Solana | SOL | `4D3SNoeKMJE2kirRt6hA6hMzwWTmeQX7XcvVPoLiWdUk` |

## Building it yourself

With [Rust](https://rustup.rs) installed:

```
cargo run --release -p papermoth
```

The downloads are made on GitHub from this source by `.github/workflows/build.yml`, which runs `tools/package.sh`. To check
that a download came from there: `gh attestation verify <file> -R CosmicSharts/Papermoth` (from version 0.1.1 on).
`DESIGN.md` says how Papermoth is built.

## Thanks and license

Pages are drawn by [hayro](https://github.com/LaurenzV/hayro), by Laurenz Stampfl and others, and the window is made
with [egui](https://github.com/emilk/egui), by Emil Ernerfeldt and others. `LICENCES.txt` names every library inside.

Papermoth is free to use, change and share under the [MIT](LICENSE-MIT) or the [Apache 2.0](LICENSE-APACHE) license,
whichever you prefer. It is not connected with Adobe. Acrobat is a trademark of Adobe.
