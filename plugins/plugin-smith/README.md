# Plugin smith

Drafts a small plugin when you ask for something none does. It keeps drafts in its own folder and
hands you a zip. **It never installs or enables one**: you read it and add it from Plugins.

## Running a draft is running unreviewed code

Checking a draft runs its tests and starts it for the conformance run. That code was written by a
model, and it runs **with your full user rights**. Nothing restricts its files or its network: the
drafts folder is where it starts, not a sandbox. Each time, you are asked first. If you say no, or
cannot be asked, only the checks that read the files are made.

Tests run with node's own test runner, have 60 seconds, and get a reduced environment.

## What the checks are

The manifest against Alexia's schema, the capability names, a pattern search for undeclared
program starts and network use (a warning, not proof), the tests, and the conformance suite.
