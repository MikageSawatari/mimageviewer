[Code]
function StartupValuePointsTo(Value, ExePath: String): Boolean;
var
  Path, Rest: String;
  Index: Integer;
begin
  Result := False;
  Value := Trim(Value);
  if Value = '' then Exit;
  if Value[1] = '"' then
  begin
    Delete(Value, 1, 1);
    Index := Pos('"', Value);
    if Index = 0 then Exit;
    Path := Copy(Value, 1, Index - 1);
    Rest := Copy(Value, Index + 1, Length(Value));
    if Rest <> '' then
      if (Rest[1] <> ' ') and (Rest[1] <> #9) then Exit;
  end
  else
  begin
    Index := 1;
    while Index <= Length(Value) do
    begin
      if (Value[Index] = ' ') or (Value[Index] = #9) then Break;
      Index := Index + 1;
    end;
    Path := Copy(Value, 1, Index - 1);
  end;
  StringChangeEx(Path, '/', '\', True);
  StringChangeEx(ExePath, '/', '\', True);
  Result := CompareText(Path, ExePath) = 0;
end;
