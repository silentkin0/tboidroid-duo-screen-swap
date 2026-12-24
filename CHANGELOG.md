# Changelog

What changed in tboi-recomp, before this project, is in [docs/tboi-recomp-changelog.md](docs/tboi-recomp-changelog.md).

## 0.2.1

- **Android 11, 12 and 12L:** the game could not be prepared after importing it ("The game could not be prepared"), whatever
  the files were. The app asked for something Android only has from 13 on. Fixed.
- The source of the translator (`translator/src`) was missing from the repository. It is there now.

## 0.2.0

- **Play together**, up to four, from the game's own Online menu, without Steam:
  - Nearby, on the same wifi or on the hotspot of one of you, with nothing to set up.
  - Far away, with a code for each friend (*Play together*, in the start menu). The two devices find each other through a
    small server (`meet/`), which only passes on where each one is; then they play directly. With mobile data it works too, unless both of you are on it.
  - Everyone needs this same version of the game and of the app. The game's players on Steam cannot be reached.
- **Playing with a finger**, on a device without a controller:
  - After starting a run by touching the menus, moving and shooting did nothing: the game was waiting for a keyboard. Fixed.
  - Touching an entry of a menu could open another one. Now it goes to the one you touch, and everything can be touched: Online,
    the pause menu, options, challenges, and yes or no. Drag to go through long lists.
  - The round buttons are out of the way in the menus, and closer to the edge on long screens.
- On phones, the start menu fits, and its background reaches the edge beside the camera.
- With many mods on (around thirty) the game no longer closes when a run begins.
- Mods with screen effects written for a desktop, such as The Sheriff, no longer break the picture.
- The lower screen shows the things of who holds the device, also when playing with others.
- Long names are whole, in every language, and item texts take fewer pages.

## 0.1.0

First version of TboiDroid Duo, built on tboi-recomp 0.3.0, for Repentance+ v1.9.7.20.

- The lower screen, in a run: map, items, stats, clock goals, item cards, bosses, second player, drawing on the map.
- The lower screen, out of a run: the completion marks of each save file while it is chosen, the character being chosen
  (what is left to beat, or how to unlock them), the diary of runs.
- What the lower screen shows is no longer drawn over the top one.
- Start menu: import from the Steam folder, languages, mods, saves, picture, touch buttons, log.
- What every collectible, trinket, card, rune and pill does, in this project's own words, in English, Spanish,
  French, German and Russian. The start menu and the lower screen speak those languages too.
- The app has none of the game's code: it translates the player's own `isaac-ng.exe` on the device, once, in a few seconds.
- Fixed against tboi-recomp: the game closing with items such as the Metronome (functions it did not have), and the
  picture drawn at 962x542, one pixel off.
- Achievements stay on with Enhanced Boss Bars and External Item Descriptions.
- The run is saved on leaving the app.
