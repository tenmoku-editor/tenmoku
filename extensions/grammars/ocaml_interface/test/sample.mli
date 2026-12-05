(** A small key-value store: the interface of [store.ml]. *)

open Stdlib

(* Keys are compared with [compare]; see {!Make} for others. *)
type key = string

(** An abstract store holding values of type ['a]. *)
type 'a t

type error =
  | Not_found of key
  | Conflict of { key : key; expected : int; actual : int }
  | Closed

type stats = {
  mutable reads : int;
  mutable writes : int;
  name : string;
}
[@@deriving show, eq]

type color = [ `Red | `Green | `Blue of int ]

(** A typed expression, as a GADT. *)
type _ expr =
  | Int : int -> int expr
  | Bool : bool -> bool expr
  | If : bool expr * 'a expr * 'a expr -> 'a expr

exception Store_error of error

val empty : unit -> 'a t
val find : 'a t -> key -> 'a option
val add : ?replace:bool -> key:key -> 'a -> 'a t -> 'a t
val fold : f:(key -> 'a -> 'acc -> 'acc) -> 'a t -> init:'acc -> 'acc
val iter : 'a. ('a -> unit) -> 'a list -> unit
val paint : [< color ] -> string
val eval : 'a expr -> 'a

val stats : 'a t -> stats
[@@ocaml.doc "Counts of the reads and writes so far."]

external length : string -> int = "store_length"

module type ORDERED = sig
  type t

  val compare : t -> t -> int
end

module type S = sig
  type elt
  type 'a t

  val empty : 'a t
  val add : elt -> 'a -> 'a t -> 'a t
  val to_list : 'a t -> (elt * 'a) list
end

(** Stores keyed by any ordered type. *)
module Make (Ord : ORDERED) : S with type elt = Ord.t

module Pair : functor (A : ORDERED) (B : ORDERED) -> ORDERED with type t = A.t * B.t

module Strings : sig
  include S with type elt = string

  val of_seq : (string * 'a) Seq.t -> 'a t
end

class type counter = object
  method incr : unit
  method value : int
end
