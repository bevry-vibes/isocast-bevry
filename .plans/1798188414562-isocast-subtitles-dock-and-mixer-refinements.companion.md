# prompt

``` json
{ "harness": "opencode", "session": "ses_d59c61f44ffeYnyB25bgn6Omz5", "message": "msg_2ac600d270015l4G8JAJvZJese", "time": "2026-12-25T08:45:06.735Z" }
```

Compact, then create a new plan/goal for these bugfixes/refinements:

make the default background blur 0.005

@Screenshot 2026-12-25 at 4.10.45 pm.png  @Screenshot 2026-12-25 at 4.20.03 pm.png @Screenshot 2026-12-25 at 4.20.05 pm.png  when looking sideways my head is no longer centered in the circle, it should be centered, such that there isn't excessive whitespace on any side - this is also evident that when looking sideways for a while, then looking straight on, event he straight on look is not centered - so in other words, a side view of the face should center in such a way that the whole head is visible and where coincidentally if I look directly at the camera then my whole head should be visible - you can use this recording `<RECORDINGS_VOLUME>/Recordings/*/2026-12-25 16-24-23 floating.mov` to test it

for the subtitles settings @Screenshot 2026-12-25 at 4.18.01 pm.png  make sure the source is first, then the speaker, then the language, as they are critical, then all the styling options

bug with the subtitles, the subtitles should fit within the source width/height, so they should shrink acccordingly instead of being cut off (overflow:none), drop any property that could interfere with that - just have a max-font-size setting, instead of a minimum - drop line-height as everything should be on one line

for subtitles, add a `Subtitles & Dubbing` dock, this dock will show selectable text for the realtime subtitles that we are generating with stats on the realtime delay, and stats on our dubbing - if it is possible, dock it on the right of the video - split it into three vertical panes, one for the original language subtitles, then the translated language subtitles, then the overall subtitle and dub statistics; the subtitle panes should be a streaming transcript, so left should be time of that subtitle line and right should be the subtitle text, beneath each sutbtitle time should be a green-to-red indicator of the delay of that sutbtiel time

@Screenshot 2026-12-25 at 4.35.31 pm.png  the `Subtitles & Dubbing` properties should have the settings like so:
Original Language: Autodetect, ...[list of supported langauges]
Subtitle Generation: a group that can be disabled/enabled
Dub Generation: a group that can be disabled/enabled
if there are re-used languages between Subtitle Generation and Dub Generation, then in the background their processing should be shared if that is more expedient (I know some models are straight audio-to-audio, so no need for audio-to-subtitle/text-to-audio pipeline)

These @Screenshot 2026-12-25 at 4.39.07 pm.png options are labelled weirdly, the `Subtitles` I assume should be the `Subtitles Generation` group enable/disable, and the `Embed Container` and `Embed file` should actually be `Embed inside the streaming container`, `Embed inside the recording container`, and `Save as files alongside the recording`

Any model dropdown anywhere for our fork's features should include a short summary of details about the model, inc performance, license, maker, etc. This summary should show on mouseover of a dropdown option, or below the dropdown on the selected model.

There currently is no ability to delete a "Audio Mixer" option. Right clicking them should allow removal. And "Advanced Audio Propreties" should also allow right click to remove. Especially as some can be without any scenes so that is the only place where they can be removed @Screenshot 2026-12-25 at 4.44.06 pm.png

---

# prompt

``` json
{ "harness": "opencode", "session": "ses_d59c61f44ffeYnyB25bgn6Omz5", "message": "msg_2ac65f860001LZEYt2BYZRxCpT", "time": "2026-12-25T08:51:34.477Z" }
```

Note for the face side centering task, you can use these as additional references:
@Screenshot 2026-12-25 at 4.47.15 pm.png  - the scene and its input in the bottom left and the currently incorrectly offset face circle on the top right

@Screenshot 2026-12-25 at 4.50.50 pm.png - the incorrectly offset face circle, more or less

@Screenshot 2026-12-25 at 4.47.56 pm.png  - the desired crop that should have been inside the face circle

@Screenshot 2026-12-25 at 4.49.14 pm.png  - the camera input at the time, more or less
