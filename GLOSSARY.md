# Scissors

Scissors combines imported media into an editable project.

## Language

**Project**:
The composition being edited, including its media library, timeline, and output settings.

**Library**:
The project's collection of imported media sources. Importing a source does not place it on the timeline.
_Avoid_: Project queue

**Source**:
An imported video, audio file, or image that can be reused in the project.

**Clip**:
An independently editable instance of a source on the timeline, with its own position, trim, and properties.

**Linked audio**:
The sound a video clip plays itself. Cuts, trims, and speed changes keep it in sync with the picture. Unlinking moves it to its own clip on an audio track and mutes the video clip; linking puts it back.
_Avoid_: Detached audio

**Track**:
A timeline lane containing a clip. Selecting a track selects that clip's properties.

**Export queue**:
Conversion jobs waiting to run or currently running.

**Edit target**:
The explicit owner of a settings read or write: the Project's output, a Clip's properties, or a standalone Source's config. The settings panel targets the selected Clip, and the export dialog targets the Project. Standalone Source targets remain for visual fixtures and source-level tests; normal startup always uses Project mode. Opening or closing a dialog never changes the settings panel's target.
