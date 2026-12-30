# Artwork card captions

Every `PosterCard` keeps its title inside the artwork. Use the shared card for movie and TV posters, album covers, artist portraits, playlists, audiobooks, and books. Do not add a caption beneath the image.

On artwork, the title takes up to two lines over a progressive blur tinted with the artwork color. If no color can be sampled, use neutral glass.

When artwork is missing or fails to load, `PosterCard` generates a cover by default. The title can span five lines on posters, three on square covers and two on wide or circular cards. Book cards narrower than 7rem limit titles to two lines.

The title and reading or playback progress stay visible. Hover or keyboard focus reveals the detail line; devices without hover show it at rest. The hover outline and play button use the same artwork accent. On a card that opens a page (`onPlay` set), the play button is its own button that plays, and the rest of the card opens the page; touch screens have no hover to reveal it, so a tap there always opens the page.

Text-first views such as tracks, chapters, and search results use list rows instead of artwork cards.
