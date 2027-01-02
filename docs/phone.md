# The pass on your phone

Answer what waits on the pass from your phone, with one thumb. Kitchen serves a small web page on
your computer; [Tailscale](https://tailscale.com) brings it to your phone. Nothing goes to the
internet.

## Set it up

You need Tailscale on the computer and on the phone, signed in with the same account.

1. In `kitchen.toml`:

   ```toml
   [phone]
   login = "you@example.com"   # your Tailscale login: nobody else gets in
   # port = 8790               # on 127.0.0.1
   ```

2. Restart the bus (`scripts\reload.ps1`, or close its tab and run `kitchen ensure`).
3. Bring the page to your tailnet:

   ```sh
   tailscale serve --bg 8790             # https, needs HTTPS certificates turned on
   tailscale serve --bg --http=80 8790   # http: still encrypted by Tailscale on its way
   ```

   `tailscale serve status` shows the address; open it by that name, not by its IP. Turn it off
   with `tailscale serve reset` (this drops everything else you serve, too).
4. On the phone: open the address, then "Add to Home Screen".

**Do not use `tailscale funnel` for it.** Funnel is for the internet. Kitchen refuses requests that
come through it, but there is no reason to let them come.

## Use it

- The queue is at the top, in the board's order; everything you tap is at the bottom.
- `‹` and `›`, or a swipe along the question, go through the queue.
- An option is sent at once. For 5 seconds `Undo` takes it back. The computer holds it, so you may
  lock the phone right away.
- `Write` is your own answer. Words not sent are kept as a draft.
- `Sous decides` and `Later 1h` do what they do on the board (later is an hour here).
- `More` fills the screen with the question, in larger letters, and the agent's terminal under it.
- A question that changed since you saw it does not take the old answer. An answer that did not
  arrive comes back with the reason, and your words stay in `Write`.

What the phone does not do yet: notifications, the other tabs, images, and picking single items of a
plan (it approves all, rejects, or sends the plan back with your words). A screen that kitchen cannot
read as a question is answered at the computer.

## Who gets in

The page listens on 127.0.0.1 only. `tailscale serve` tells kitchen who is calling, and only `login`
is let in: not other people of your tailnet, not tagged devices. A program running on your computer
could pretend to be `tailscale serve`; such a program can also run `kitchen answer` itself.
