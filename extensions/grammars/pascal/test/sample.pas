{ Sample unit for the Pascal grammar. }
unit Shapes;

{$mode objfpc}{$H+}

interface

uses
  SysUtils, Classes;

type
  TColor = (Red, Green, Blue);
  TColors = set of TColor;

  TPoint = record
    X, Y: Integer;
  end;

  TShape = class(TObject)
  private
    FName: string;
    FSides: Integer;
  protected
    procedure SetName(const AValue: string);
  public
    constructor Create(const AName: string; ASides: Integer);
    destructor Destroy; override;
    function Describe(var Count: Integer): string; virtual;
    property Name: string read FName write SetName;
  end;

const
  MaxShapes = 255;
  Mask = $FF;

var
  Counter: Integer;

procedure Run;

implementation

(* Old style block comment *)
constructor TShape.Create(const AName: string; ASides: Integer);
begin
  inherited Create;
  FName := AName;
  FSides := ASides;
end;

destructor TShape.Destroy;
begin
  inherited Destroy;
end;

procedure TShape.SetName(const AValue: string);
begin
  FName := AValue;
end;

function TShape.Describe(var Count: Integer): string;
begin
  Inc(Count);
  Result := 'It''s a ' + FName + #13#10;
end;

function Twice(X: Integer): Integer;
begin
  asm
    mov rax, rdx
    add rax, rax
    ret
  end;
end;

procedure Run;
var
  I, N: Integer;
  Shape: TShape;
  Colors: TColors;
begin
  Colors := [Red..Green];
  N := 0;
  Shape := TShape.Create('square', 4); // line comment
  try
    for I := 1 to 10 do
      Inc(N, I and Mask);
    for I := 10 downto 1 do
      Dec(N);
    while N > 100 do
      N := N div 2;
    repeat
      Inc(N);
    until N >= 3;
    case N of
      1: WriteLn('one');
      2..5: WriteLn('few');
    else
      WriteLn(Shape.Describe(N));
    end;
    if (Blue in Colors) and (N <> 0) then
      Exit
    else
      WriteLn('done');
  except
    on E: Exception do
      WriteLn(E.Message);
  end;
  try
    Shape.Free;
  finally
    Counter := 0;
  end;
end;

initialization
  Counter := 0;

end.
