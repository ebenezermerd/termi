# termi for Claude Code

Tells [termi](https://github.com/ebenezermerd/termi) what each command is for, and when it has ended.

```bash
claude plugin marketplace add ebenezermerd/termi
claude plugin install termi@termi
```

termi must be installed too. Sessions of Claude Code that are already open see the plugin after `/reload-plugins`, or when they start again.

It only listens. Its hooks run in the background and print nothing, so they cannot change, slow down or allow a command. Nothing leaves your computer.
