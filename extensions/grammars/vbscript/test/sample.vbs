Option Explicit
' Inventory report: a Windows Script Host sample.

REM Constants and module-level variables
Const MAX_ITEMS = 10
Const GREETING = "She said ""hello"" to the script"
Const MASK = &HFF
Dim fso, shell, items(), total, started
Dim isReady : isReady = True
started = #1/1/2000#
total = 0

Class Item
    Private m_name
    Private m_count

    Public Property Get Name()
        Name = m_name
    End Property

    Public Property Let Name(ByVal value)
        m_name = value
    End Property

    Public Property Set Owner(ByRef obj)
        Set m_owner = obj
    End Property

    Public Default Property Get Count()
        Count = m_count
    End Property

    Public Sub Add(ByVal n)
        m_count = m_count + n
    End Sub
End Class

Function Classify(ByVal n)
    Select Case n
        Case 0
            Classify = "none"
        Case 1, 2, 3
            Classify = "few"
        Case Else
            Classify = "many"
    End Select
End Function

Sub Report(ByRef label, ByVal value)
    WScript.Echo label & ": " & value
End Sub

On Error Resume Next
Set fso = CreateObject("Scripting.FileSystemObject")
If Err.Number <> 0 Then
    WScript.Echo "No file system: " & Err.Description
    Err.Clear
End If
On Error GoTo 0

ReDim Preserve items(MAX_ITEMS)
Set shell = CreateObject("WScript.Shell")

Dim i, name
For i = 0 To MAX_ITEMS Step 2
    total = total + i * 2
    If i > 6 Then
        Exit For
    ElseIf i = 4 Then
        Call Report("four", i)
    Else
        Report "step", i
    End If
Next

For Each name In Array("a", "b", "c")
    If name = "b" Then WScript.Echo "found " & name
Next

Do While total < 100
    total = total + 10
Loop

Do Until total <= 0 Or Not isReady
    total = total - 25
Loop

While total < 5
    total = total + 1
Wend

With shell
    .Popup GREETING, 1
End With

Dim thing
Set thing = New Item
thing.Name = "widget"
thing.Add 3
If thing Is Nothing Or IsNull(total) Or IsEmpty(started) Then WScript.Quit 1
Report Classify(thing.Count), total And MASK
Set thing = Nothing
Dim unset, unknown
unset = Empty
unknown = Null
