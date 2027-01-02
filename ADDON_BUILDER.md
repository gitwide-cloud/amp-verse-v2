# AMP Verse add-on builder · native engine preview

## 1. Prompt to give your AI

Build the add-on described in my brief. Follow this guide exactly. Use only what it lists. Deliver the `.ampaddon` file(s), the source, the tests and a README with a 'Missing from the guide' section.

## 2. What your add-on can use

An add-on is a program that runs on your computer with your account. These permissions limit what it can ask AMP Verse to do. They don't limit what the program itself can do on your computer. Install add-ons only from people you trust.

Only the following calls and events are exposed. List each target in `uses` and request the named permission. An event also needs `events.subscribe:<topic>` for the topic or its engine wildcard.

### library 2.0.0-alpha.2 (Lite, Full, Server)

#### `library.songs` - `library.read` - 5000 ms

```json
{
  "params": {
    "$schema": "http://json-schema.org/draft-07/schema#",
    "properties": {
      "limit": {
        "format": "uint",
        "maximum": 1000.0,
        "minimum": 1.0,
        "type": "integer"
      },
      "offset": {
        "format": "uint",
        "minimum": 0.0,
        "type": "integer"
      },
      "query": {
        "type": [
          "string",
          "null"
        ]
      },
      "sort": {
        "type": [
          "string",
          "null"
        ]
      }
    },
    "required": [
      "limit",
      "offset"
    ],
    "title": "Songs",
    "type": "object"
  },
  "reply": {
    "$schema": "http://json-schema.org/draft-07/schema#",
    "definitions": {
      "Analysis": {
        "enum": [
          "done",
          "yours",
          "new_cues",
          "waiting",
          "running",
          "failed"
        ],
        "type": "string"
      },
      "Match": {
        "enum": [
          "exact",
          "fuzzy"
        ],
        "type": "string"
      },
      "SongRow": {
        "properties": {
          "analysis": {
            "$ref": "#/definitions/Analysis"
          },
          "analysis_error": {
            "type": [
              "string",
              "null"
            ]
          },
          "analysis_error_code": {
            "type": [
              "string",
              "null"
            ]
          },
          "art": {
            "type": [
              "string",
              "null"
            ]
          },
          "artist": {
            "type": [
              "string",
              "null"
            ]
          },
          "bpm": {
            "format": "double",
            "type": [
              "number",
              "null"
            ]
          },
          "cues": {
            "format": "uint",
            "minimum": 0.0,
            "type": "integer"
          },
          "cues_yours": {
            "type": "boolean"
          },
          "energy": {
            "format": "double",
            "type": [
              "number",
              "null"
            ]
          },
          "id": {
            "type": "string"
          },
          "key": {
            "type": [
              "string",
              "null"
            ]
          },
          "match": {
            "$ref": "#/definitions/Match"
          },
          "on": {
            "items": {
              "type": "string"
            },
            "type": "array"
          },
          "path": {
            "type": "string"
          },
          "rating": {
            "type": "string"
          },
          "rating_source": {
            "type": "string"
          },
          "size": {
            "format": "uint64",
            "minimum": 0.0,
            "type": "integer"
          },
          "title": {
            "type": "string"
          }
        },
        "required": [
          "analysis",
          "cues",
          "cues_yours",
          "id",
          "match",
          "on",
          "path",
          "rating",
          "rating_source",
          "size",
          "title"
        ],
        "type": "object"
      }
    },
    "properties": {
      "did_you_mean": {
        "type": [
          "string",
          "null"
        ]
      },
      "songs": {
        "items": {
          "$ref": "#/definitions/SongRow"
        },
        "type": "array"
      },
      "total": {
        "format": "uint",
        "minimum": 0.0,
        "type": "integer"
      }
    },
    "required": [
      "songs",
      "total"
    ],
    "title": "Page",
    "type": "object"
  },
  "params_example": {
    "limit": 10,
    "offset": 0
  },
  "reply_example": {
    "did_you_mean": null,
    "songs": [
      {
        "analysis": "waiting",
        "art": null,
        "artist": null,
        "bpm": null,
        "cues": 0,
        "cues_yours": false,
        "energy": null,
        "id": "example",
        "key": null,
        "match": "exact",
        "on": [],
        "path": "Example.wav",
        "size": 16044,
        "title": "Example"
      }
    ],
    "total": 1
  }
}
```

#### `library.song` - `library.read` - 5000 ms

```json
{
  "params": {
    "$schema": "http://json-schema.org/draft-07/schema#",
    "properties": {
      "id": {
        "type": "string"
      }
    },
    "required": [
      "id"
    ],
    "title": "SongParams",
    "type": "object"
  },
  "reply": {
    "$schema": "http://json-schema.org/draft-07/schema#",
    "definitions": {
      "Cue": {
        "properties": {
          "id": {
            "type": "string"
          },
          "kind": {
            "type": "string"
          },
          "label": {
            "type": "string"
          },
          "number": {
            "format": "uint16",
            "minimum": 0.0,
            "type": [
              "integer",
              "null"
            ]
          },
          "seconds": {
            "format": "double",
            "type": "number"
          }
        },
        "required": [
          "id",
          "kind",
          "label",
          "seconds"
        ],
        "type": "object"
      },
      "Preparation": {
        "properties": {
          "bpm": {
            "format": "double",
            "type": [
              "number",
              "null"
            ]
          },
          "cue_in": {
            "format": "double",
            "type": "number"
          },
          "cue_out": {
            "format": "double",
            "type": [
              "number",
              "null"
            ]
          },
          "key": {
            "type": [
              "string",
              "null"
            ]
          }
        },
        "required": [
          "cue_in"
        ],
        "type": "object"
      },
      "Tags": {
        "properties": {
          "album": {
            "type": [
              "string",
              "null"
            ]
          },
          "artist": {
            "type": [
              "string",
              "null"
            ]
          },
          "genre": {
            "type": [
              "string",
              "null"
            ]
          },
          "rating": {
            "format": "uint8",
            "minimum": 0.0,
            "type": [
              "integer",
              "null"
            ]
          },
          "title": {
            "type": [
              "string",
              "null"
            ]
          },
          "track": {
            "type": [
              "string",
              "null"
            ]
          },
          "year": {
            "type": [
              "string",
              "null"
            ]
          }
        },
        "type": "object"
      }
    },
    "properties": {
      "analysis_error": {
        "type": [
          "string",
          "null"
        ]
      },
      "analysis_error_code": {
        "type": [
          "string",
          "null"
        ]
      },
      "cues": {
        "items": {
          "$ref": "#/definitions/Cue"
        },
        "type": "array"
      },
      "dj_pads": {
        "items": {
          "items": [
            {
              "format": "uint16",
              "minimum": 0.0,
              "type": "integer"
            },
            {
              "format": "double",
              "type": "number"
            },
            {
              "type": "string"
            },
            {
              "type": "string"
            }
          ],
          "maxItems": 4,
          "minItems": 4,
          "type": "array"
        },
        "type": "array"
      },
      "id": {
        "type": "string"
      },
      "path": {
        "type": "string"
      },
      "preparation": {
        "$ref": "#/definitions/Preparation"
      },
      "rating": {
        "type": "string"
      },
      "rating_source": {
        "type": "string"
      },
      "size": {
        "format": "uint64",
        "minimum": 0.0,
        "type": "integer"
      },
      "tags": {
        "$ref": "#/definitions/Tags"
      },
      "title": {
        "type": "string"
      }
    },
    "required": [
      "cues",
      "dj_pads",
      "id",
      "path",
      "preparation",
      "rating",
      "rating_source",
      "size",
      "tags",
      "title"
    ],
    "title": "Song",
    "type": "object"
  },
  "params_example": {
    "id": "example"
  },
  "reply_example": {
    "cues": [],
    "id": "example",
    "path": "Example.wav",
    "preparation": {
      "bpm": null,
      "cue_in": 0,
      "cue_out": null,
      "key": null
    },
    "size": 16044,
    "tags": {},
    "title": "Example"
  }
}
```

#### `library.artwork` - `library.read` - 5000 ms

```json
{
  "params": {
    "$schema": "http://json-schema.org/draft-07/schema#",
    "properties": {
      "id": {
        "type": "string"
      },
      "size": {
        "format": "uint32",
        "maximum": 1024.0,
        "minimum": 1.0,
        "type": "integer"
      }
    },
    "required": [
      "id",
      "size"
    ],
    "title": "Artwork",
    "type": "object"
  },
  "reply": {
    "pattern": "^data:image/png;base64,",
    "type": "string"
  },
  "params_example": {
    "id": "example",
    "size": 64
  },
  "reply_example": "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII="
}
```

#### `library.stats` - `library.read` - 5000 ms

```json
{
  "params": {
    "additionalProperties": false,
    "type": "object"
  },
  "reply": {
    "$schema": "http://json-schema.org/draft-07/schema#",
    "properties": {
      "analysed": {
        "format": "uint",
        "minimum": 0.0,
        "type": [
          "integer",
          "null"
        ]
      },
      "devices": {
        "format": "uint",
        "minimum": 0.0,
        "type": "integer"
      },
      "folders": {
        "format": "uint",
        "minimum": 0.0,
        "type": "integer"
      },
      "last_scan": {
        "format": "uint64",
        "minimum": 0.0,
        "type": [
          "integer",
          "null"
        ]
      },
      "songs": {
        "format": "uint",
        "minimum": 0.0,
        "type": "integer"
      },
      "total_size": {
        "format": "uint64",
        "minimum": 0.0,
        "type": "integer"
      },
      "waiting": {
        "format": "uint",
        "minimum": 0.0,
        "type": "integer"
      }
    },
    "required": [
      "devices",
      "folders",
      "songs",
      "total_size",
      "waiting"
    ],
    "title": "Stats",
    "type": "object"
  },
  "params_example": {},
  "reply_example": {
    "analysed": 0,
    "devices": 0,
    "folders": 1,
    "last_scan": null,
    "songs": 1,
    "total_size": 16044,
    "waiting": 1
  }
}
```

### player 2.0.0-alpha.3 (Lite, Full, Server)

#### `player.play` - `player.control` - 60000 ms

```json
{
  "params": {
    "additionalProperties": false,
    "not": {
      "required": [
        "song",
        "queue_index"
      ]
    },
    "properties": {
      "queue_index": {
        "minimum": 0,
        "type": "integer"
      },
      "song": {
        "type": "string"
      }
    },
    "type": "object"
  },
  "reply": {
    "type": "null"
  },
  "params_example": {
    "song": "example"
  },
  "reply_example": null
}
```

#### `player.pause` - `player.control` - 5000 ms

```json
{
  "params": {
    "additionalProperties": false,
    "type": "object"
  },
  "reply": {
    "type": "null"
  },
  "params_example": {},
  "reply_example": null
}
```

#### `player.stop` - `player.control` - 5000 ms

```json
{
  "params": {
    "additionalProperties": false,
    "type": "object"
  },
  "reply": {
    "type": "null"
  },
  "params_example": {},
  "reply_example": null
}
```

#### `player.seek` - `player.control` - 5000 ms

```json
{
  "params": {
    "additionalProperties": false,
    "properties": {
      "seconds": {
        "minimum": 0,
        "type": "number"
      }
    },
    "required": [
      "seconds"
    ],
    "type": "object"
  },
  "reply": {
    "type": "null"
  },
  "params_example": {
    "seconds": 10
  },
  "reply_example": null
}
```

#### `player.next` - `player.control` - 60000 ms

```json
{
  "params": {
    "additionalProperties": false,
    "type": "object"
  },
  "reply": {
    "type": "null"
  },
  "params_example": {},
  "reply_example": null
}
```

#### `player.previous` - `player.control` - 60000 ms

```json
{
  "params": {
    "additionalProperties": false,
    "type": "object"
  },
  "reply": {
    "type": "null"
  },
  "params_example": {},
  "reply_example": null
}
```

#### `player.queue` - `player.read` - 5000 ms

```json
{
  "params": {
    "additionalProperties": false,
    "type": "object"
  },
  "reply": {
    "properties": {
      "ids": {
        "items": {
          "type": "string"
        },
        "type": "array"
      },
      "start": {
        "type": [
          "integer",
          "null"
        ]
      }
    },
    "required": [
      "ids",
      "start"
    ],
    "type": "object"
  },
  "params_example": {},
  "reply_example": {
    "ids": [],
    "start": null
  }
}
```

#### `player.set_queue` - `player.control` - 5000 ms

```json
{
  "params": {
    "additionalProperties": false,
    "properties": {
      "ids": {
        "items": {
          "minLength": 1,
          "type": "string"
        },
        "type": "array"
      },
      "start": {
        "minimum": 0,
        "type": "integer"
      }
    },
    "required": [
      "ids",
      "start"
    ],
    "type": "object"
  },
  "reply": {
    "type": "null"
  },
  "params_example": {
    "ids": [
      "example"
    ],
    "start": 0
  },
  "reply_example": null
}
```

#### `player.enqueue` - `player.control` - 5000 ms

```json
{
  "params": {
    "additionalProperties": false,
    "properties": {
      "ids": {
        "items": {
          "minLength": 1,
          "type": "string"
        },
        "type": "array"
      },
      "position": {
        "enum": [
          "next",
          "end"
        ]
      }
    },
    "required": [
      "ids",
      "position"
    ],
    "type": "object"
  },
  "reply": {
    "type": "null"
  },
  "params_example": {
    "ids": [
      "example"
    ],
    "position": "next"
  },
  "reply_example": null
}
```

#### `player.set_volume` - `player.control` - 5000 ms

```json
{
  "params": {
    "additionalProperties": false,
    "properties": {
      "volume": {
        "maximum": 1,
        "minimum": 0,
        "type": "number"
      }
    },
    "required": [
      "volume"
    ],
    "type": "object"
  },
  "reply": {
    "type": "null"
  },
  "params_example": {
    "volume": 0.5
  },
  "reply_example": null
}
```

#### `player.state` - `player.read` - 5000 ms

```json
{
  "params": {
    "additionalProperties": false,
    "type": "object"
  },
  "reply": {
    "properties": {
      "part": {
        "enum": [
          "original",
          "vocals",
          "instrumental"
        ]
      },
      "queue_index": {
        "type": [
          "integer",
          "null"
        ]
      },
      "song": {
        "type": [
          "string",
          "null"
        ]
      },
      "state": {
        "enum": [
          "playing",
          "paused",
          "stopped"
        ]
      }
    },
    "required": [
      "state",
      "part",
      "song",
      "queue_index"
    ],
    "type": "object"
  },
  "params_example": {},
  "reply_example": {
    "part": "original",
    "queue_index": null,
    "song": null,
    "state": "stopped"
  }
}
```

#### `player.position` - `player.read` - 5000 ms

```json
{
  "params": {
    "additionalProperties": false,
    "type": "object"
  },
  "reply": {
    "properties": {
      "duration": {
        "type": "number"
      },
      "seconds": {
        "type": "number"
      }
    },
    "required": [
      "seconds",
      "duration"
    ],
    "type": "object"
  },
  "params_example": {},
  "reply_example": {
    "duration": 0,
    "seconds": 0
  }
}
```

#### `player.settings` - `player.read` - 5000 ms

```json
{
  "params": {
    "additionalProperties": false,
    "type": "object"
  },
  "reply": {
    "properties": {
      "volume": {
        "maximum": 1,
        "minimum": 0,
        "type": "number"
      }
    },
    "required": [
      "volume"
    ],
    "type": "object"
  },
  "params_example": {},
  "reply_example": {
    "volume": 0.5
  }
}
```

Event `player.position` needs `player.read`. Its data matches the `player.position` reply above.

Event `player.queue` needs `player.read`. Its data matches the `player.queue` reply above.

Event `player.state` needs `player.read`. Its data matches the `player.state` reply above.

### playlists 2.0.0-alpha.4 (Lite, Full, Server)

#### `playlists.list` - `playlists.read` - 120000 ms

```json
{
  "params": {
    "additionalProperties": false,
    "type": "object"
  },
  "reply": {
    "items": {
      "required": [
        "id",
        "name"
      ],
      "type": "object"
    },
    "type": "array"
  },
  "params_example": {},
  "reply_example": [
    {
      "id": "example",
      "name": "Public playlist"
    }
  ]
}
```

#### `playlists.get` - `playlists.read` - 120000 ms

```json
{
  "params": {
    "properties": {
      "id": {
        "type": "string"
      }
    },
    "required": [
      "id"
    ],
    "type": "object"
  },
  "reply": {
    "type": "object"
  },
  "params_example": {
    "id": "example"
  },
  "reply_example": {
    "id": "example",
    "song_ids": []
  }
}
```

#### `playlists.preview_source` - `library.read` - 120000 ms

```json
{
  "params": {
    "properties": {
      "body": {
        "type": "string"
      }
    },
    "required": [
      "body"
    ],
    "type": "object"
  },
  "reply": {},
  "params_example": {
    "body": "#EXTM3U"
  },
  "reply_example": {}
}
```

#### `playlists.import_source` - `playlists.write` - 120000 ms

```json
{
  "params": {
    "properties": {
      "body": {
        "type": "string"
      }
    },
    "required": [
      "body"
    ],
    "type": "object"
  },
  "reply": {},
  "params_example": {
    "body": "#EXTM3U"
  },
  "reply_example": {}
}
```

### Permission catalog

Permission names alone do not make a feature available. Screen rendering, file, display, streaming and media brokers are pending.

| Permission | Scope | User sees |
|---|---|---|
| `bookshelf.create` | Official Lab only, register locally made audiobooks with aligned text | Add audiobooks you make to Bookshelf |
| `podcasts.transcript` | Official Bookshelf only, share timed transcript cues for matching downloaded episodes | Send transcribed episode cues to Podcasts |
| `library.read` | Library song list, search, song details, artwork | Read your music library |
| `library.add` | Register a file it saved through files.download | Add songs it downloads to your library |
| `player.read` | Now playing, queue, position (and player.* events) | See what's playing |
| `player.control` | Play, pause, skip, seek, set queue | Control playback |
| `playlists.read` | Read playlists | Read your playlists |
| `playlists.write` | Create and edit playlists | Change your playlists |
| `genius.read` | Analysis results (BPM, key, grid, sections) | Read song analysis |
| `cast.send` | List cast targets, send a stream, stop | Send audio or video to your speakers and TVs |
| `remote.read` | Guest URL, request list | See guest requests |
| `discord` | Post and read through AMP Verse's Discord bot | Use your Discord bot |
| `files.download` | Write files only under Music/Downloads/&lt;addon-id>/, through the host's file broker | Save downloads to your music folder |
| `net.lan` | Declared only. Add-ons open their own sockets (see the trust note) | Use your home network |
| `net.internet` | Declared only. Add-ons open their own sockets (see the trust note) | Use the internet |
| `audio.output` | Play audio through the Player's outputs | Play sound through AMP Verse |
| `mic` | Record from the microphone while its screen is open | Use your microphone |
| `video.play` | The host plays a video file or stream inside its screen.web | Play videos |
| `display.fullscreen` | Open its screen.web full screen on a chosen display | Show full screen on a display |
| `display.offscreen` | Render its screen.web off-screen into frames | Make video from its screen |
| `display.stream` | Publish that render as a live H.264 HLS stream | Stream its screen to other devices |
| `video.feed` | Push frames that show inside its screen.web | Show live video it receives |
| `web.publish` | Serve pages under /addons/&lt;id>/… (with a key; LAN only unless remote access is on) | Publish a page on your network |
| `events.subscribe:<topic>` | Subscribe to one topic pattern, e.g. player.* | Get updates about &lt;topic> |

### Allowed skin token sources

--amp-accent, --amp-accent-cyan, --amp-accent-green, --amp-accent-violet, --amp-accent-yellow, --amp-bg, --amp-bg-deep, --amp-border, --amp-danger, --amp-danger-soft, --amp-deck-a, --amp-deck-b, --amp-dur, --amp-dur-fast, --amp-dur-slow, --amp-ease-in, --amp-ease-in-out, --amp-ease-out, --amp-field, --amp-focus-blur, --amp-focus-scale, --amp-font, --amp-font-display, --amp-gold, --amp-info, --amp-info-soft, --amp-label, --amp-label-spacing, --amp-line, --amp-ok, --amp-ok-soft, --amp-on-accent, --amp-on-deck-a, --amp-on-deck-b, --amp-on-text, --amp-panel, --amp-radius, --amp-radius-lg, --amp-radius-md, --amp-radius-pill, --amp-radius-sm, --amp-radius-xl, --amp-radius-xs, --amp-raised, --amp-raised-low, --amp-scrim, --amp-selected, --amp-shadow-art, --amp-shadow-menu, --amp-text, --amp-text-dim, --amp-text-muted, --amp-text-soft, --amp-warn, --amp-warn-soft, --amp-wave

### Theme variables

--amp-accent, --amp-accent-cyan, --amp-accent-green, --amp-accent-pink, --amp-accent-violet, --amp-accent-yellow, --amp-bg, --amp-bg-deep, --amp-border, --amp-danger, --amp-danger-soft, --amp-deck-a, --amp-deck-b, --amp-dur, --amp-dur-fast, --amp-dur-slow, --amp-ease-in, --amp-ease-in-out, --amp-ease-out, --amp-edge, --amp-edge-strong, --amp-field, --amp-font, --amp-font-display, --amp-font-logo, --amp-font-time, --amp-gold, --amp-hold-ms, --amp-info, --amp-info-soft, --amp-label, --amp-label-spacing, --amp-line, --amp-ok, --amp-ok-soft, --amp-on-accent, --amp-on-deck-a, --amp-on-deck-b, --amp-on-text, --amp-on-update-fill, --amp-panel, --amp-pop-scale, --amp-radius, --amp-radius-lg, --amp-radius-md, --amp-radius-pill, --amp-radius-sm, --amp-radius-xl, --amp-radius-xs, --amp-raised, --amp-raised-low, --amp-scrim, --amp-selected, --amp-shadow-art, --amp-shadow-menu, --amp-text, --amp-text-2, --amp-text-3, --amp-text-dim, --amp-text-muted, --amp-text-soft, --amp-update-fill, --amp-warn, --amp-warn-soft, --amp-wave, --amp-well

## 3. Limits

API 1. Newer versions are refused. Platforms are windows-x64, linux-x64, linux-arm64. Store persistent data in `AMP_ADDON_DATA`. Use the per-method deadlines above. Allow 5 seconds for hello and 2 seconds for stop.

| Limit | Maximum |
|---|---:|
| burst | 200 |
| default_timeout_ms | 5000 |
| entries | 4096 |
| manifest_bytes | 65536 |
| message_bytes | 1048576 |
| package_bytes | 536870912 |
| requests_per_second | 50 |
| state_bytes | 4194304 |
| subscriptions | 256 |
| ui_levels | 24 |
| ui_nodes | 1024 |

## 4. Rules for building with an AI

Use only the methods and permissions above. Omit anything missing and explain it under **Missing from the guide**. Request the minimum permissions and explain each one. Show a clear message for denied, rate_limited, timeout and not_installed. Never retry in a loop. Keep personal files, real media, keys and passwords out of packages. Use host settings for secrets only when supported. Run check and run --fake-core before delivery.

### Android deployment target

Android: your add-on runs on the user's server; its screens show on Android through the server.

Server relay support is pending in this preview. Native ZIP programs run on desktop and server only.

### Optional integrations

An add-on owns the actions it contributes to other modules. Declare the methods it exports, allowed callers, required engines and permissions. Calls always go through Core. A host must check the caller and its current grants on each call, including after an action was displayed.

The planned extension interface lets Add-on Manager register available actions with Core for supported menus. Generic menu contributions are pending. Do not invent manifest fields or rely on a custom button appearing in another module. Use only published methods and topics. Keep optional integrations separate from mandatory dependencies so the base feature works without a companion add-on.

## 5. Manifest reference

Package a ZIP with addon.json at its root, README.md, a 256×256 icon.png, bin/<platform>/ executables and LICENSES/ notices. Optional assets/ and web/ folders hold static files. Use relative slash-separated paths. Avoid symlinks, device names and duplicate names even across letter case.

- api is 1. id is community.publisher.name in lowercase letters and digits, up to 64 characters including dots. Plain IDs are reserved.
- name is the display name. title is the compact heading. description explains the purpose. publisher contains name and an optional url.
- Optional icon_letter requests one or two uppercase ASCII letters or digits for the launcher mark. Official marks take priority.
- version and min_app are semantic versions of the package and minimum host.
- provides lists kinds. Use ["engine"] for this preview. entry maps each supported platform to its relative executable path. web identifies the HTML entry if packaging screen.web assets.
- uses maps engine IDs to semantic version requirements, for example {"library":">=1"}. Only declare engines you require. Missing engines prevent installation.
- exports lists objects with name, params and reply JSON Schemas and a callers array of permitted engine IDs. An empty array keeps other engines out. defs holds reusable schema definitions.
- permissions lists objects such as {"name":"library.read","why":"Count your tracks."}. The user can revoke grants during execution.
- contributes is optional. Omit it while extension activation is pending.
- pack writes size_bytes and files. The latter maps every payload path except addon.json itself to sha256: followed by 64 lowercase hexadecimal digits.

### Match the user's skin

See the companion [skin builder guide](SKIN_BUILDER.md) for the meaning of each theme variable.

Declare custom colours with `"skin_tokens":[{"name":"--hot","from":"--amp-danger"},{"name":"--ink","from":"on:--amp-panel"}]`. Use unique variable names starting with two hyphens followed by ASCII letters, digits, underscores or hyphens. The `--amp-` prefix is reserved. Choose sources from the allowed list above. The optional `on:` prefix requests readable text over the source colour. Runtime delivery is pending.

For a web screen, list each layout part in the manifest. For example, use `"skin_parts":[{"name":"clock","about":"The clock in the corner"}]` and label that element `data-part="community.example.counter:clock"`. Replace the prefix with your own ID. Names must be unique and match `^[a-z][a-z0-9-]{0,30}$`.

The screen host is in development. When available, link `/_amp/kit.css` and `/_amp/skin.css`. Use the listed theme variables and kit classes for all surfaces, text and accents. Avoid fixed colours. Reserve `--amp-ok`, `--amp-warn`, `--amp-danger` and `--amp-info` for status messages. Test with Modern black, Light and Classic.

Only accept `amp:skin` messages from the parent window at the expected host origin. Apply the supplied `css`. Load a non-null `layout_url` in a stylesheet link for this screen and remove the old link when the value becomes null.

## 6. Protocol

Run from the install directory. The environment provides AMP_ADDON_ID, AMP_ADDON_API and AMP_ADDON_DATA. Read one UTF-8 JSON object per line on stdin and flush each reply on stdout. Put diagnostics on stderr without personal data. Malformed stdout ends the session.

```json
{"kind":"request","engine":"community.example.counter","id":0,"method":"hello","params":{"api":1,"app_version":"2.0.0-alpha.14","platform":"windows-x64","grants":["library.read"]}}
```

Reply with the exact parsed addon.json object under ok.manifest. The starter does this for you. After hello, choose unique outgoing IDs and correlate replies by ID. Never provide an origin.

```json
{"kind":"request","engine":"library","id":42,"method":"stats","params":{}}
{"kind":"reply","id":42,"error":{"code":"denied","message":"This add-on doesn't have permission: library.read"}}
{"kind":"subscribe","topics":["player.position"]}
{"kind":"announcement","engine":"player","topic":"player.position","seq":8,"data":{"seconds":1,"duration":60}}
{"kind":"unsubscribe","topics":["player.position"]}
```

Treat addons.grants announcements as a reason to recheck access. On stop, flush a reply with ok set to null and exit.

## 7. Packaging and checking

Install Rust stable and put amp-addon on PATH. From the parent directory run the following Windows PowerShell example. On Linux replace the executable paths with target/release/starter and package/bin/linux-x64/starter or the linux-arm64 equivalent, then use cp.

```powershell
amp-addon new community.example.starter --kind engine
Set-Location community.example.starter
cargo build --release
Copy-Item target/release/starter.exe package/bin/windows-x64/starter.exe
amp-addon pack package --out starter.ampaddon
amp-addon check starter.ampaddon
amp-addon run starter.ampaddon --fake-core --call ping '{}'
```

Expect {"alive":true}. The fixture creates a temporary profile with one generated song and silent output. It grants requested Library read and Player read/control permissions only. Run executes native code with your account's privileges. Only run trusted packages.
