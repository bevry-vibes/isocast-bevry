# prompt

``` json
{ "harness": "opencode", "session": "ses_d59c61f44ffeYnyB25bgn6Omz5", "message": "msg_2ad59c20f001wLaJ3q5qdexlPJ", "time": "2026-12-25T13:17:50.857Z" }
```

create a new plan for these follow-up bugfixes/issues, and commence work

in our sutbitles & dubbing dock, there should be a toggle in the top right of each subtitle pane for "auto-scroll" which shoudl default to enabled

the subtitles sources should have non-fixed aspect ratios
@Screenshot 2026-12-25 at 9.08.33 pm.png  and default to be the entire width of the viewport

remove this stats section @Screenshot 2026-12-25 at 9.09.21 pm.png  and instead have a fixed single line below the subtitles pane headers for their current and average delay

the dub pane should be simialr to the subtitles panes, in that there should be a header, then a line underneath with its current and average delay, and if low-hanging where a likewise transcript with where it is currently at in its dubbing

for the dub options @Screenshot 2026-12-25 at 9.09.21 pm.png  there is no need for separate track, as the "subtitles & dub" source @Screenshot 2026-12-25 at 9.12.35 pm.png   is already the separate track - the checkbox for this shoudl be "Retain Background Audio" which seems like it could be difficult or dependant on the model, so disable it if the dub/model does not support that easily - we can do it as a documented stretch goal in the future for removing vocals and overlaying at the correct timestamp

---

# prompt

``` json
{ "harness": "opencode", "session": "ses_d59c61f44ffeYnyB25bgn6Omz5", "message": "msg_2ad5c52a7001wTqY76I40E4M58", "time": "2026-12-25T13:20:48.825Z" }
```

the floating face preview does not do the radial audio spectrum
@Screenshot 2026-12-25 at 9.19.52 pm.png  - also its audio sources dropdown should be limited to what is available to its scene @Screenshot 2026-12-25 at 9.20.19 pm.png
