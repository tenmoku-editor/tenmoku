Option Explicit On
Imports System
Imports System.Collections.Generic

' A small inventory model.
REM The same comment, spelled the old way.
Namespace Inventory
    Public Interface IPriced
        Function Total() As Decimal
    End Interface

    Public Class Item
        Implements IPriced

        Private ReadOnly _name As String
        Private _count As Integer = 0
        Public Shared Created As Integer

        Public Sub New(ByVal name As String, ByVal count As Integer)
            _name = name
            _count = count
            Created += 1
        End Sub

        Public Property Name As String
            Get
                Return _name
            End Get
            Set(ByVal value As String)
                Throw New InvalidOperationException("Name is read only")
            End Set
        End Property

        Public Function Total() As Decimal Implements IPriced.Total
            Return _count * 2.5D
        End Function

        <System.Obsolete("Use Add")>
        Public Sub Restock(ByRef amount As Integer)
            If amount > 100 Then
                amount = 100
            ElseIf amount < 0 Then
                amount = 0
            Else
                _count = _count + amount
            End If
        End Sub
    End Class

    <Serializable>
    Public Class Perishable
        Inherits Item

        Public Sub New(ByVal name As String)
            MyBase.New(name, 1)
        End Sub
    End Class
End Namespace

Module Program
    Function Describe(ByVal grade As Integer) As String
        Select Case grade
            Case 1, 2
                Return "low"
            Case 3 To 5
                Return "mid"
            Case Else
                Return "high"
        End Select
    End Function

    Sub Main()
        Dim items As New List(Of String)
        Dim started As Date = #1/15/2024#
        Dim quote As String = "She said ""hi"" and left"
        Dim total As Integer = 0
        Dim twice As Func(Of Integer, Integer) = Function(x As Integer) x * 2

        For i As Integer = 1 To 10 Step 2
            total = total + twice(i)
        Next

        For Each name As String In items
            Console.WriteLine("Item: " & name & " " & quote)
        Next

        While total > 0
            total -= 7
        End While

        Do
            total += 1
        Loop Until total >= 3

        Try
            Dim result As Integer = 10 \ total
            Console.WriteLine(Describe(result))
        Catch ex As DivideByZeroException
            Console.WriteLine(ex.Message)
        Finally
            Console.WriteLine("done")
        End Try
    End Sub
End Module
