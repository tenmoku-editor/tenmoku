Attribute VB_Name = "Inventory"
Option Explicit

#Const DebugMode = 1

#If VBA7 Then
Private Declare PtrSafe Function GetTickCount Lib "kernel32" () As Long
#Else
Private Declare Function GetTickCount Lib "kernel32" () As Long
#End If

Private Const MaxRows As Long = 500
Public Const Title As String = "Stock ""report"""

Public Type Item
    Name As String
    Quantity As Long
    Price As Currency
End Type

Public Enum Level
    Low = 1
    Medium = 2
    High = 3
End Enum

Private Total As Double

' Sum the quantities of every item.
Public Function CountItems(ByVal items() As Item, Optional ByRef skipped As Long = 0) As Long
    Dim i As Long
    Dim n As Long
    For i = LBound(items) To UBound(items)
        If items(i).Quantity > 0 Then
            n = n + items(i).Quantity
        ElseIf items(i).Quantity < 0 Then
            skipped = skipped + 1
        Else
            Rem nothing to count
        End If
    Next i
    CountItems = n
End Function

Public Sub Report()
    Dim ws As Worksheet
    Dim cell As Range
    Dim row As Long
    Dim text As String

    On Error GoTo handler
    Set ws = ThisWorkbook.Worksheets("A")
    row = 1

    With ws
        .Range("A1").Value = Title
        .Range("A1").Font.Bold = True
    End With

    For Each cell In ws.Range("B2:B10")
        Select Case cell.Value
            Case 0
                text = "empty"
            Case 1 To 9
                text = "few"
            Case Else
                text = "many"
        End Select
        cell.Offset(0, 1).Value = text
    Next cell

    Do While row < MaxRows
        row = row + 1
        If row Mod 100 = 0 Then Debug.Print "row " & row
    Loop

    Exit Sub
handler:
    MsgBox "Failed: " & Err.Description, vbExclamation
End Sub
