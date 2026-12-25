# prompt

``` json
{ "harness": "opencode", "session": "ses_d59c61f44ffeYnyB25bgn6Omz5", "message": "msg_2aa81703e001YV56yYUlX8Yaks", "time": "2026-12-25T00:02:19.403Z" }
```

subtitles onyl show for a few seconds then disappear for most of the talking time - they are still severely broken - in the "Floating Video" and "BG-Remove Video" scenes, there should be subtitles pretty much all the time like 90% as I am talking throughout the entire video

---

# prompt

``` json
{ "harness": "opencode", "session": "ses_d59c61f44ffeYnyB25bgn6Omz5", "message": "msg_2aa861964001D3DgGAFTEqwKWu", "time": "2026-12-25T00:12:17.800Z" }
```

another bug, changing the properties of a "Floating Face" source does not change it's live preview at all -- also the propreties need to be better visibly grouped, to make the settings situation more legible

---

# prompt

``` json
{ "harness": "opencode", "session": "ses_d59c61f44ffeYnyB25bgn6Omz5", "message": "msg_2aa8a551f001zVtxmoWxaW6Cpx", "time": "2026-12-25T00:12:25.922Z" }
```

also, the face is still crammed inside the circle - the entire face crop result should start at the circle top and circle bottom - instead the circle has large margins, cutting off a lot of the face crop

drop all our custom video filters except for:
Background Processing (have it have options for Background Removal, and Background Blur)

rename the "Floating Face" source to "Face Video"

make sure our custom sources have unique icons that represent them

---

# prompt

``` json
{ "harness": "opencode", "session": "ses_d59c61f44ffeYnyB25bgn6Omz5", "message": "msg_2aa8cf1ac0010aDGtYRnogpmNn", "time": "2026-12-25T00:15:15.362Z" }
```

another bug, the "Floating Video" and "BG-Remove Video" scenes should never pop into an avatar, my face is visible throughout the entire thing. It pops for a few frames to an avatar. Sot he avatar fallback needs to be less sensitive/responsive - waiting say a few seconds of no face, let's say checking every 3 seconds

---

# prompt

``` json
{ "harness": "opencode", "session": "ses_d59c61f44ffeYnyB25bgn6Omz5", "message": "msg_2aa8ee268001RN06ZGTufEzaAM", "time": "2026-12-25T00:17:05.216Z" }
```

make sure there is a new plan for these bug fixes, starting with "subtitles onyl show for a few seconds"

also, our plans should follow our bevry-vibes/skills plan(s).md document, as well as their companions - this currently is not the case - companions currentyl are not ai-export companions - here are the session ids that worked on this project ses_d888ec909ffdluxuBSYbHVVRpl ses_d59c61f44ffeYnyB25bgn6Omz5 (there may be others)

---

# prompt

``` json
{ "harness": "opencode", "session": "ses_d59c61f44ffeYnyB25bgn6Omz5", "message": "msg_2aa918ec9001vY7MgoX174uh7b", "time": "2026-12-25T00:20:09.290Z" }
```

subtitle options should only list what is available to that scene (inc audio mixer sources avvailable to all scenes)

Also it would be nice field is something generic like `Subtitles 7` it instead should be using a live updating name field based on what source they have selected instead (live updating stops when they Add/cancel/back - no need to keep updating once added)

---

# prompt

``` json
{ "harness": "opencode", "session": "ses_d59c61f44ffeYnyB25bgn6Omz5", "message": "msg_2aa9837c40015FBRmXKrJtlhwC", "time": "2026-12-25T00:27:28.647Z" }
```

> drop all our custom video filters except for:
> Background Processing (have it have options for Background Removal, and Background Blur)

Sorry, we still want Face Crop as one of the filters, as it is useful still for the "BG-Remove Video" scene
