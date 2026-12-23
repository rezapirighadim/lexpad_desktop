# intro7 audio: sources

Everything here is Lexpad's own. The score and the effects are in `apps/web/scripts/intro7/sound/`: the intro
film's mix is made from them, and the app does not ship them. No third-party audio is used.
Built by `apps/web/scripts/intro7/` (build_score.py, build_sfx.py, build_vo.py).

| File             | Source                                                                                     |
| ---------------- | ------------------------------------------------------------------------------------------ |
| score.m4a        | Synthesised offline, Lexpad's own (build_score.py: numpy synthesis, no samples)            |
| bed.m4a          | Synthesised offline, Lexpad's own (build_score.py)                                         |
| sfx/tick.m4a     | Owned ElevenLabs SFX `intro-video/audio/sfx/ui_tap.wav`, pitched up 3 semitones            |
| sfx/tap.m4a      | Owned ElevenLabs SFX `intro-video/audio/sfx/ui_tap.wav`                                    |
| sfx/dust.m4a     | Owned ElevenLabs SFX `intro-video/audio/sfx/dust_scatter.wav`                              |
| sfx/ding.m4a     | Owned ElevenLabs SFX `intro-video/audio/sfx/skit/ding.wav`                                 |
| sfx/card.m4a     | Owned ElevenLabs SFX `intro-video/audio/sfx/skit/card_flip.wav`                            |
| sfx/cardsoft.m4a | Owned ElevenLabs SFX `intro-video/audio/sfx/skit/card_flip.wav` (first 0.25 s)             |
| sfx/type.m4a     | Owned ElevenLabs SFX `intro-video/audio/sfx/skit/thumb_typing.wav` (repeated to 2 s)       |
| sfx/shimmer.m4a  | Owned ElevenLabs SFX `intro-video/audio/sfx/mastered_shimmer.wav`                          |
| sfx/pop.m4a      | Owned ElevenLabs SFX `intro-video/audio/sfx/skit/msg_pop.wav` (first 0.27 s)               |
| sfx/chime.m4a    | Owned ElevenLabs SFX `intro-video/audio/sfx/rung_chime.wav`                                |
| sfx/done.m4a     | Owned, `apps/web/scripts/intro7/sound/source/done.mp3`                                     |
| sfx/whoosh.m4a   | Synthesised offline, Lexpad's own (build_sfx.py)                                           |
| sfx/swish.m4a    | Synthesised offline, Lexpad's own (build_sfx.py)                                           |
| sfx/swipe1-4.m4a | Synthesised offline, Lexpad's own (build_sfx.py)                                           |
| sfx/whip.m4a     | Synthesised offline, Lexpad's own (build_sfx.py)                                           |
| sfx/hitlight.m4a | Synthesised offline, Lexpad's own (build_sfx.py)                                           |
| sfx/shutter.m4a  | Synthesised offline, Lexpad's own (build_sfx.py)                                           |
| vo/set-it-up.m4a | Owned ElevenLabs voice (Mark), slice of `apps/web/scripts/intro7/sound/source/v4-hand.mp3` |
