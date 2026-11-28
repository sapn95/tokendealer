# 0005 — The order of pots follows pressure

**Status:** accepted, 2026-11-28.

## The problem

A flat-rate pot loses what it has left at its reset, so the pot to use next is
the one that would lose the most. The pots do not count alike: Claude Code has
a window of five hours and one of seven days, Kiro and Copilot count a month.
A share left says little without the time it has to last. Some pots are paid
per use and should come last, and of some nothing is known yet.

## The decision

Each window gets a pressure: the share of the quota that is left divided by
the share of the window's time that is left. Above 1.0 quota will expire
unused at the current pace. Below 1.0 the window is running hot and will be
empty before the reset.

A weekly window with 40% left and 42 hours of its 168 to go has 0.40 over
0.25, a pressure of 1.6. A monthly one with 60% left and 24 of 30 days to go
has 0.60 over 0.80, which is 0.75. The weekly pot goes first although it has
less left.

A window whose reset has passed has no pressure. It has started afresh and
counts as untouched, but how long the new window lasts is not known before the
client reports it again.

A pot with one window has the pressure of that window. Claude Code has two,
and the pressure of such a pot is taken in two steps:

1. If any window is below 1.0, the lowest pressure counts. That window bounds
   what can be used now, however much another window would lose.
2. Otherwise the pressure of the longest window counts, and of two windows of
   that length the first. A short window comes back within hours whatever is
   done with it. The long one is the quota that is paid for and gone at its
   reset.

Take a Claude Code pot at the start of work. The five-hour window has used 1%
and has 4.5 of its 5 hours left: 0.99 over 0.90 is 1.1. The week has used 20%
and ends in 10 of its 168 hours: 0.80 over 0.06 is 13.4. No window is below
1.0, so the week counts and the pot has 13.4. A monthly pot with 90% left and
21 of 30 days to go has 0.90 over 0.70, about 1.29, and goes second. Hours
later the five-hour window is 96% used with one hour to go: 0.04 over 0.20 is
0.2. The pot now has 0.2 and goes behind the monthly one, although its week is
still about to expire.

A pot is as full as its emptiest window. A pot with nothing left is exhausted,
one with no more than its `reserve_percent` left is reserved, and neither
takes work. The order then compares, in turn:

1. usable before not usable;
2. higher `priority`;
3. flat before metered;
4. higher pressure, where an unknown pressure counts as 1.0;
5. a pot with a reading before one without;
6. the position in the configuration file.

Pots that cannot take work stay ordered by when they reset, soonest first.

A pot nothing is known about counts as one that is exactly on pace. It goes
behind a pot that would let quota expire and ahead of one that is known to be
running hot. A pot whose windows have all passed their reset since they were
read counts the same way.

## What was rejected

Most left first. The weekly and the monthly window above are the case against
it: the monthly pot would be drawn down with weeks to go while the weekly
quota expires.

Soonest reset first. The reset orders only the pots that cannot take work.
Among usable ones a short window would always win, whether or not anything
would be lost in it.

Unknown pots last, or first. Nothing says that such a pot is ahead of its
window or behind it, so it counts as neither.

Always the lowest pressure of a pot's windows, with a window past its reset
counted as 1.0. That was the rule at first. A five-hour window that was only
just opened sits near 1.0, and a Claude Code pot at the start of work was
ranked by it. Its week stayed hidden behind the short window, and a monthly
pot went first while most of a paid week expired within hours.

## What it costs

Pressure needs a reset time and a window length. A reading without them counts
as 1.0, which is a guess in the middle.

The rule assumes the current pace goes on.

It is fed with estimates where the client gives no count of its own. Copilot's
numbers are always an estimate, Kiro's are one until `refresh` has run.

`priority` and cost come before pressure. A flat pot that is almost empty
still goes before a metered one, as long as it is above its reserve.

A short window that runs hot decides alone. A Claude Code pot whose week is
about to expire is ranked by its five-hour window for as long as that one is
below 1.0. A window that counts one model only is kept as a remark and does
not enter the order.

After a reset the pot is ranked without the window that started afresh, until
the client reports it again. For Claude Code that is the next status line of a
session on that pot.

The time share is never taken as less than 0.01 and the pressure never exceeds
100, so in the last hundredth of a window every pot with more than a hundredth
left has the same pressure.
