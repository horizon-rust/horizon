# Hosts

The compiled slices are built for these computers, the game's and, where listed, the dedicated server's:

{{#sdk-hosts}}

On an unsupported host, the launcher reports that native mods cannot be built on that computer. If the SDK for a
supported build host lacks a required slice, the diagnostic names the build and the missing archives.

Writing a mod needs no compiled slice: the API source in `.horizon/sdk/` is the same on every computer, so
`cargo horizon-mod` writes and checks a mod on any computer `cargo` runs on. Only building it into the game needs the
slices of the computer that plays it.
