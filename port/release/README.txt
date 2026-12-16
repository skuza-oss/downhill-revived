Downhill Revived - a PC port of Downhill Domination (PS2)
=========================================================

This is a fan project. It is not made, endorsed or supported by Sony Interactive Entertainment,
Incognito Entertainment or anyone who holds rights to the game. It contains no game data: the
game reads its program data, graphics, sound and everything else from your own copy of the disc
each time it starts.

What you need
- Windows 10 or 11 (64-bit), a graphics card with Direct3D 12 or Vulkan. Without one the game
  draws with Windows' software renderer (WARP), slowly.
  Or a Mac with Apple Silicon (M1 or later) on macOS 11 or later, or Linux on a 64-bit PC with
  Vulkan and glibc 2.35 or later (the AppImage carries the launcher's WebKitGTK; the zip needs
  WebKitGTK 4.1 from your distribution: libwebkit2gtk-4.1-0, already there with GNOME).
  The Mac and Linux builds are experimental: they may have problems the Windows build doesn't.
  Please report them with your dhd.log.
  There is also an experimental Android build (an .apk on the release page) with every online
  race, as here.
- Speed: about 60 fps at 1x-2x needs a 4-thread CPU from about 2016 and integrated graphics such
  as Intel UHD 620 or AMD Vega 8 with 4 GB RAM; 4x and up wants a 6-core CPU and a GTX 1060 /
  RX 580 class card or better. On Android: a Helio G80 / Snapdragon 680 class phone with 4 GB RAM,
  with Performance Mode on. The full table is in docs/PLAYING.md ("System requirements").
- Your own dump of the Downhill Domination USA disc (SCUS-97177) as an .iso file. Other regions
  and modified images are refused.

How to play
1. Install it, or unzip it. No download is signed by a developer certificate (the project has
   none), so the system asks once:
   Windows installer (DownhillRevived-<version>-win-setup.exe): installs for your user, without
   admin rights, into %LOCALAPPDATA%\Programs\Downhill Revived, with Start menu and
   desktop shortcuts. SmartScreen may say it doesn't recognise the app: More info > Run anyway.
   Uninstall it from Settings > Apps > Installed apps.
   Windows zip: unzip this folder anywhere you can write to (not Program Files). It is portable:
   your files stay in it.
   macOS: open the .dmg and drag Downhill Revived to Applications (or unzip the zip and move it
   there), and start it from Applications. The first time it is blocked (it is not from an
   identified developer): open System Settings > Privacy & Security, click Open Anyway next to
   Downhill Revived, and confirm.
   Linux: make the .AppImage executable (chmod +x) and run it; on a Steam Deck, add it to Steam
   as a non-Steam game for Game Mode. Or unzip the zip anywhere you can write to and run
   DownhillRevived.
2. Run Downhill Revived (DownhillRevived.exe in the zip), the launcher (dhd.exe opens it too).
   It keeps the game up to date and holds the settings, your rider name for online races, the
   patch notes and a link to the Discord server. Press PLAY.
   It speaks English, Brazilian Portuguese, Spanish, French, German, Italian, Japanese and
   Simplified Chinese (machine-translated): Settings > Game > Language; the game stays in English.
3. The first time, the launcher asks for your disc image (Choose disc): choose your .iso. It is
   checked and remembered in dhd.ini; you are only asked again if the file moves or changes.
   The launcher's Settings > Game can change it later. The game also checks every file of the
   image once; if one differs from the USA disc's, the main menu says so once, naming the file.

Straight into the game (Steam, a shortcut): start the launcher with --play, e.g.
DownhillRevived.exe --play, or the AppImage with --play. The game starts at once with your saved
settings and the launcher closes with it. The launcher's window opens instead when it needs you
(no disc image chosen yet, a disc image the game can't use, Update Now in the ONLINE menu).
Updates follow auto_update: the check runs while you play; "on" installs a newer release after
you quit, "ask" offers it the next time the window opens.
Steam (a Steam Deck in Game Mode too): in Desktop Mode, Steam > Games > Add a Non-Steam Game to My
Library, pick the AppImage (Windows: DownhillRevived.exe), then Properties > Launch Options:
--play. Choose your disc image in the launcher once first.
macOS: open -a "Downhill Revived" --args --play

Controls
A controller works out of the box: Xbox pads, DualSense, DualShock 4, Switch Pro, 8BitDo and most
other USB or Bluetooth pads (through SDL3 and its controller database), with vibration where the
pad has motors. The buttons go by position, as on a PlayStation pad: bottom = Cross, right =
Circle, left = Square, top = Triangle. A pad SDL doesn't know can be added with a line in SDL's
format in gamecontrollerdb.txt beside dhd.exe.
Button icons (REVIVED SETTINGS > Button Icons, the launcher's Settings > Controls): Auto shows the
buttons of player 1's controller: A B X Y and LB RB LT RT on Xbox pads and a Steam Deck, B A Y X
and L R ZL ZR on Switch pads, the game's own symbols on PlayStation pads and the keyboard. Or
choose PlayStation, Xbox or Nintendo.
Stick dead zone (REVIVED SETTINGS > Dead Zone, Settings > Controls): how far a stick moves before the
rider responds. Game is the PS2's own (about 36% of the travel); smaller steers sooner, larger
ignores a drifting stick. The launcher's Controls tab shows your stick and what the rider gets.

No controller? The keyboard plays a whole race (only while the game's window is in front; it
works together with a controller):
    Arrow keys       move in menus; steer and lean while riding (they tilt the stick
                     gradually, so a short tap steers a little and holding steers fully)
    Space or X       Cross: confirm; pedal (press twice: sprint)
    Esc, Backspace   Triangle: back in menus. While riding Esc pauses, Backspace brakes
    S                Triangle: brake (in the air: tweak a trick)
    Enter            START: start the race on the race setup screen, pause
    Tab              SELECT: hold + up/down changes the camera, with Q looks back,
                     press twice to bail out
    Z / C            Square / Circle: punch / kick
    A / D            L1 / R1: tricks (both together: Superman)
    Q / E            L2 / R2: tricks; E (R2) is also bunny hop
    W                R3: sprint
    F                L3: powerslide
Letters are places on the keyboard as on a US one: on AZERTY or QWERTZ use the keys in the same
places (e.g. Square is the key left of X, wherever its label says Z, W or Y).
The game's own controls screen (OPTIONS > CONTROLS) and its trick lists name the PlayStation
buttons; the keys above stand for them.

Your own keys and buttons: REVIVED SETTINGS > Controls in the game, or the launcher's Settings >
Controls > Bindings. Choose the key or controller button for each PlayStation button, a main and
an alternate, for the keyboard and for each of four controllers, plus
Swap Sticks, Swap L1/L2, Swap R1/R2 (for pads that report a shoulder as its trigger) and Invert
per stick axis on a controller. In the game, Cross on a button's row waits
up to five seconds for the new key or button (Esc cancels), Square clears it, Triangle or Esc goes
back; changes save at once. The dimmed "also" binding is the alternate, changed in the launcher
(click a slot, right-click clears; the game takes it at its next start). A key or button another
PlayStation button had swaps between the two. Cross, Triangle, START, R1 and the d-pad always keep
a key or button on the keyboard and on each controller, so you can't lock yourself out of the
menus; Esc always goes back and pauses. Reset brings the layouts above back. dhd.ini keeps them
as the lines keyboard and pad1 to pad4, one for each player's controller (docs/PLAYING.md in the
repository explains them).

Settings: OPTIONS > REVIVED SETTINGS in the game's menu, the first row, with Display, Graphics,
Controls, Online and Game tabs (L1/R1 switch them): resolution, display mode, window size,
picture shape, scaling, widescreen, skip movies, vibration, dead zone, button icons, your keys
and buttons, the size of online riders' names (Off, Small, Medium as the original, Large),
texture pack, font, the Performance group, Native VU, FPS & Ping (frames a second; online the round trip
to the room's server, "SERVER N MS", and to the race network, "RACE N MS"; in a race "RIDERS N
MS", how old the other riders' positions are when they arrive). Changes are saved to dhd.ini.
Performance (Graphics tab): Performance Mode ON turns off the riders' shadows and the sun's glow,
the lens flare's ghosts and the particles (dust, dirt, spray), which runs faster on slower PCs and
phones; each of the three can also be set alone (dhd.ini shadows, lens_flare, particles = 0).
They change only the picture, at once, online too.
Native VU (Graphics tab; the launcher's Graphics page too): the PS2's VU1 programs that place the
world, the lit objects and the shadows run on your graphics card instead of being emulated, which
is faster. It is on by default (dhd.ini native_vu = on or off); it changes only the picture, at
once, online too. If your graphics card can't run it, the game says so in dhd.log and goes on
without it. If something in the picture looks wrong, turn it OFF and send us your dhd.log.

Font: the game's text is drawn with sharp edges at any resolution ("font = sharp", the
default). The sharp font is made in memory from the font on your disc each time the game
starts; nothing is saved. "font = original" (REVIVED SETTINGS > Font, at the next start) draws it as
the PS2 does. A texture pack that replaces the font wins over both.

Graphics and controls
- On the native renderer, try 1.25x, 1.5x or 1.75x if 1x looks rough and 2x runs slowly.
  FXAA or SMAA smooths edges. Anisotropic filtering keeps textures clearer at an angle.
  These settings take effect on the next start.
- In the launcher's Controls tab, choose a controller and Test controller to see live input
  without navigating menus. Press Esc to finish or wait 15 seconds.

NVIDIA DLSS (Windows, native renderer, Direct3D 12)
All three settings start off. In the launcher's Graphics tab, choose DLAA to smooth edges
at output resolution or DLSS Super Resolution to reconstruct the picture from a smaller
image. Quality, Balanced, Performance and Ultra Performance use progressively smaller inputs.

DLSS 5 Neural Rendering is a separate experimental effect that changes how the scene looks.
Frame Generation adds an intermediate picture between game frames without changing the
simulation. It requires Reflex and hardware-accelerated GPU scheduling in Windows.
Choosing either option while DLSS is off selects DLAA. Frame Generation pauses Frame Warp
while it runs. If Frame Generation cannot start, Frame Warp remains available on supported
systems.

Frame Generation uses NVIDIA Streamline on supported RTX 40 and newer cards. On GeForce
RTX 20 and 30 cards, enabling it also downloads the experimental community runtime
dlssg_for_sm86 (146 MB). The launcher keeps its files in the game's data folder. Support
depends on the card and driver.

On GeForce RTX 20, 30 and 40 series cards, Neural Rendering uses the experimental
DLSS Unlocked community mod with OptiScaler and a modified, unsigned model. Play
downloads about 745 MB on first use and starts a private copy of the game. The first
race may pause while the model loads. Turn Neural Rendering off and restart to run
the ordinary game again. Other cards use the signed NVIDIA model when supported.
Neural Rendering resolution starts at 100% of the DLSS input size. Auto aims for 720
lines at launch. With 1080p DLAA on an RTX 3070, try 50% for speed or 66.7% for more
detail. Super Resolution uses a smaller input, so the same scale processes fewer pixels.
The display resolution stays the same. You can also enable Frame Generation with Reflex.
For community NR messages, see dlss-nr/NR-v0.10.11/OptiScaler.log in the data folder.

Each feature needs a compatible NVIDIA GPU and driver. On first use, press Play while online
so the launcher can download and verify the required files. If a feature is unsupported
or its files are missing or fail verification, the game skips it. Check dhd.log for details.
To restore ordinary anti-aliasing, turn off Neural Rendering, Frame Generation and DLSS,
then restart the game.

NVIDIA Reflex (Windows, native DirectX 12)
In the launcher's Graphics tab, choose On for low latency or On + Boost to keep GPU clocks
high. Boost can increase power use. Both use the installed NVIDIA driver.

Reflex 2 Frame Warp is experimental on RTX. Enabling it also turns on Reflex. On the first
Play, the launcher downloads and verifies the NVIDIA runtime (about 1 MB). Later runs use the
local copy. If the download fails, the game still starts and the launcher retries next time.
Frame Warp adjusts the chase camera in single-view races. Reach limits each turn correction.
The race HUD and full-screen fades stay unwarped. If the game cannot tell where the HUD
starts, it skips correction. Lower reach if you see a seam around translucent panels in turns.

Texture packs (upscale mods)
Texture replacement packs made for PCSX2 work unchanged (PNG files named by PCSX2's texture
hash). Packs are made by their authors and are not part of this game; get one yourself. Either
- put the pack's files in a folder textures\SCUS-97177\replacements beside dhd.ini (your
  data folder, below), or
- name the pack's folder in dhd.ini (its full path), e.g. the one PCSX2 uses:
    texture_pack = <Documents>\PCSX2\textures\SCUS-97177\replacements
OPTIONS > REVIVED SETTINGS > Texture Pack turns it off or on (at the next start); in dhd.ini that is
"textures = off" or "on". Replacements load in the background the first time a texture shows,
so the game's own texture can show for a moment first. texture_cache_mb = N sets how much
graphics memory they may use (default: half the card's, at most 2048).

Your files
The game keeps them in one data folder: the zip's own folder, or for an installed copy
  Windows   %APPDATA%\Downhill Revived
  macOS     ~/Library/Application Support/Downhill Revived
  Linux     ~/.local/share/downhill-revived (the AppImage)
An update or uninstall never deletes them.
- dhd.ini       your settings, one "key = value" per line.
- saves\card1\  memory card 1: your saves. Copy this folder to back them up.
- dhd.log       messages from the last run. Attach it when you report a problem.
- dhd-previous.log  the log of the run before. If you started the game again after a crash,
                    the crash is in this one.

Updates
The launcher looks for a newer version when it opens and shows Update in its footer. Update
downloads it, checks it and puts it in place. Without a network you can still play. An update
replaces the files of the release only: dhd.ini and saves\ are never touched. You can also update
by hand: copy the files of a newer version over your folder (a release holds no dhd.ini and no
saves, so yours are kept). Installed copies update themselves the same way; the AppImage replaces
itself with the new release's AppImage.
In dhd.ini:
    auto_update = ask    ask before updating (the default); on: update without asking;
                         off: never look
    update_url =         where to look; empty means the official releases on GitHub. It can
                         name a latest.json of your own (version, url of the zip, its sha256).

Online races (experimental)
Choose ONLINE in the main menu: create a public or private race, or join one from the list or
with its code. It works out of the box, on the project's official server
(wss://dhd.skuza.app). Every player in a room needs the same USA disc image and the same release
of the game: a room of another release shows as OTHER VERSION in the list. A release the server
no longer takes is told "A new version is out. Update to play online." and offered Update Now,
which closes the game and lets the launcher update it.
In a race the riders' data goes over Cloudflare's network, from the Cloudflare location nearest
to you (UDP); where a network blocks UDP the game falls back to an encrypted connection on port
443 by itself.
Room Region (a row of the ONLINE menu, dhd.ini room_region): where the rooms you create run.
Auto picks by the Cloudflare location you reach; or choose EU West, EU East, NA East, NA West,
Asia NE, Asia SE or Oceania.
START in an online race opens the room's menu over the running race (RESUME, BACK TO THE ROOM,
END THE RACE for the host, LEAVE THE ROOM); the race goes on for everyone else. When you are the
only one still racing it is the game's own pause.
MOSH PIT (ARENA) online is a Mosh Bowl round with the game's own rules: two minutes, points per
hit, then COMBAT RESULTS, and the room ranks the players by their scores.
P2P races (ONLINE > Create A P2P Race): a private room, joined with its 7-character code, whose
race data goes directly between the players' games. One game, the hub (the creator first, the
next player if it leaves), passes the others' data on; a player who can't reach it races over
Cloudflare's network in the same room. The room, its rules and the results still run on the
server. In a P2P room the other players can see your network (IP) address: the game says so when
you create or join one. Play P2P races with people you trust.
Running your own server is optional: put its address on the "server =" line of dhd.ini, e.g.
    server = wss://races.example.org
A server of your own can keep an older version playing (its MIN_VERSION setting); then point
update_url at your own latest.json, or set auto_update = off.
What the official server keeps, against cheaters and abuse: a log of who joined which race (the
time, the room, your rider name, the game's version, your country, a keyed hash of your internet
address, never the address itself, and the game's install id, a random number kept in dhd.ini
as install_id), deleted after 14 days; bans go by that hash or install id, until they end. No
other player ever sees your address's hash or your install id, and outside P2P rooms no other
player sees your address.

Known gaps
- The 2-4 player split screens have not been checked in widescreen.
- Online races have been tested with two games (PC and Mac) and up to nine scripted players,
  not yet with ten people on ten PCs.

RecompLauncher on Linux and macOS
RecompLauncher handles updates and supplies the data folder. If you played the Linux beta,
copy your old saves from usr/bin/saves in the unpacked game or from
~/.local/share/downhill-revived/saves to the saves folder in recompdata before uninstalling.
Keep a backup and select your disc in RecompLauncher again.

Source code, building and bug reports: see the project's repository.
Licence: GPL-3.0-or-later (LICENSE.txt). Third-party notices: THIRD-PARTY-NOTICES.txt.
The original game, its data, names and trademarks belong to their owners.
