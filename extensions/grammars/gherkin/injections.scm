; Ours: the repository ships no injection query.

; A doc string that names its content: """json or ```xml.
((doc_string
  (media_type) @injection.language
  (doc_string_content) @injection.content)
  (#set! injection.include-children))

; The same by MIME type: """application/json.
((doc_string
  (media_type) @_type
  (doc_string_content) @injection.content)
  (#match? @_type "^application/(.+[+])?json$")
  (#set! injection.language "json")
  (#set! injection.include-children))
((doc_string
  (media_type) @_type
  (doc_string_content) @injection.content)
  (#match? @_type "^(application|text)/(.+[+])?xml$")
  (#set! injection.language "xml")
  (#set! injection.include-children))
