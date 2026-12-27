# Nifty Desk

Watches your Kotak Neo account: Nifty with a mark at every trade, the delta of all positions through the day, the option
chain with your lots at each strike, positions, orders and a trade log. It only reads. It cannot place, change or cancel
an order.

## Start

1. Run `niftydesk.exe`. At first it shows a demo with made-up prices and trades.
2. Click Login at the top right. Notepad opens the file `.env`: fill it in, save, and the login starts by itself. Keep
   that file to yourself.

`niftydesk.exe --demo` shows the demo even when `.env` is there.

## Trades on the chart

B below a candle is a buy, S above it a sell; full where a position begins, hollow where one ends. Trades too near to
each other share a badge; zoom in and they part. Point at a badge to see its trades from entry to exit, with a green or
red line between them and what each made. Point at a strike in the chain or the list of positions to see all its trades.
The lots opened first are closed first.

Net delta comes in two ways: "× lots" is all you hold, "1 lot" counts every position as a single lot. Both are rupees
per point of the index.

## Positions on the chart

"Positions" above the chart draws each position as a bar at its strike for as long as it was held: green when it made
money, red when it lost, thicker with more lots. Calls stand on the strike, puts hang below it. The column beside it
lists what is held, with lots and open P&L. This works live and on a past day.

## A past day

Click Past day at the top right and open the CSV of closed orders from Kotak. The desk then shows that day: the index
with every trade, P&L and delta through the day, and what was held at each moment. Move the mouse over a chart to go
through the day, click to stay at a moment, double click to let go. "Back to live" is in the same list.

Your own trade prices and the final P&L are exact, before charges. Kotak has no prices of expired options, so between
your trades P&L and delta are estimates.

## What is saved

Colours (top right) and the panel sizes are kept too: drag the space between two panels, double click it to reset.

The folder `data` keeps `trades.jsonl` (each entry and exit with price, Nifty and margin in use) and one
`delta-<date>.csv` a day. Index prices of past days you looked at are kept there too. Margin and delta are known only for the time the app was running; Kotak has no history of them.

## Build

```powershell
cargo build --profile fast
```
