;; The pair at the caret: the angle brackets of a tag.

(STag "<" @open ">" @close)
(ETag "</" @open ">" @close)
(EmptyElemTag "<" @open "/>" @close)
