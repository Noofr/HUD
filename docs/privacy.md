# Privacy

The HUD runs on your computer and has no server of its own: nothing is collected, and session transcripts and project files stay where they are. This is all that it sends out:

| What | To | When |
|---|---|---|
| **The sign-in that Claude Code stored**, to ask how much of your plan is used | Anthropic (`api.anthropic.com`), nowhere else | Every two minutes, only if you switch on **Plan limits** (`usage.plan_limits`; a `config.json` from before that setting existed counts as on) |
| Nothing by itself: it runs `agy usage`, and Antigravity's own program asks how much of that plan is used | Google, by Antigravity | Every ten minutes, only with **Plan limits** on and while you use Antigravity |
| A question for the newest version, and its download | GitHub | Every hour, unless `update.enabled` is `false` |
| A question for an add-on, and its download | GitHub | When you press **Look**, and once a day for newer versions of those you installed, unless `modules.check_updates` is `false` |
| A request for the album cover | Spotify's picture server | On a Mac or on Linux, when Spotify plays a song and you switched **Music** on |
| What an add-on asks for | The websites that you approved for it | While it is on the dashboard |
| Open and past sessions with their titles and project folders, permission requests, how much of your plan is used, what music plays and its cover, and the settings that are shared | Your other computers | Only if you paired them |

The **Feed** tile asks only programs on the same computer. The first row matters most: that sign-in can use your Claude account. The HUD reads it from where Claude Code keeps it, does not store it, and does not log it. Without it the meters show an estimate from the logs on your computer.

How the HUD protects what it has: [SECURITY.md](../SECURITY.md).
