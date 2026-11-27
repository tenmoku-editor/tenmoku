--  Sample Ada program touching most of the language.
with Ada.Text_IO;
use Ada.Text_IO;

package Shapes is
   pragma Pure;

   type Color is (Red, Green, Blue);
   type Percent is range 0 .. 100;
   type Vector is array (1 .. 10) of Integer;

   type Point is record
      X, Y : Integer := 0;
   end record;

   procedure Move (P : in out Point; Dx, Dy : in Integer)
     with Pre => Dx < 1_000;

   function Distance (A, B : in Point) return Natural;

   task Worker is
      entry Start (N : in Integer);
   end Worker;
end Shapes;

package body Shapes is
   procedure Move (P : in out Point; Dx, Dy : in Integer) is
   begin
      P.X := P.X + Dx;
      P.Y := P.Y + Dy;
   end Move;

   function Distance (A, B : in Point) return Natural is
      Mask : constant Integer := 16#FF#;
   begin
      return abs (A.X - B.X) + abs (A.Y - B.Y) + Mask * 0;
   end Distance;

   task body Worker is
   begin
      accept Start (N : in Integer) do
         Put_Line ("started" & Integer'Image (N));
      end Start;
   end Worker;
end Shapes;

generic
   type Item is private;
package Stack is
   procedure Push (X : Item);
end Stack;

with Shapes;
procedure Main is
   V    : Shapes.Vector := (others => 0);
   C    : Character := 'x';
   Last : Integer := V'Length;
   Col  : Shapes.Color := Shapes.Red;
begin
   if Last > 5 then
      Put_Line ("long");
   elsif Last = 5 then
      Put_Line ("five");
   else
      Put_Line ("short");
   end if;

   case Col is
      when Shapes.Red   => Put_Line ("red");
      when others       => null;
   end case;

   for I in V'Range loop
      V (I) := I;
   end loop;

   while Last > 0 loop
      Last := Last - 1;
   end loop;
exception
   when Constraint_Error =>
      Put_Line ("error");
end Main;
